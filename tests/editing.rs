//! Editing and deleting the user's unread messages (REQ-046) on a real
//! bridge: a fake Claude session whose inbox refuses connections keeps the
//! user's messages pending until the test opens it. Unix only.
#![cfg(unix)]
use serde_json::{Value, json};
use session_bridge::{
    protocol::{EditItem, Reply, Request},
    transport::{self, PeerFrame},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{net::UnixListener, time::timeout};
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, eventually};

fn private_dir() -> (tempfile::TempDir, PathBuf) {
    let sockets = tempfile::Builder::new()
        .prefix("sb-ed-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    (sockets, dir)
}
/// An inbox that refuses every connection: a send to it stays pending.
// A regular file, not a socket: discovery lists the session, since the path
// exists (src/discovery/native.rs:420), and every connect is refused before
// any connect(2) (src/platform/unix.rs:92, :64-71), so its messages stay
// pending (src/transport.rs:127-133). A listener bound and dropped instead
// can be inherited by a parallel test's child on macOS, which has no
// SOCK_CLOEXEC, and then accepts (#89).
fn closed_inbox(path: &Path) {
    fs::write(path, "").unwrap();
}
fn open_inbox(path: &Path) -> UnixListener {
    let _ = fs::remove_file(path);
    let listener = UnixListener::bind(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    listener
}
fn add_session(node: &Node, name: &str, inbox: &Path) -> (String, PathBuf) {
    let id = Uuid::new_v4();
    let record = json!({"pid": std::process::id(), "sessionId": id, "cwd": "/work/mono",
        "messagingSocketPath": inbox, "name": name, "status": "idle", "kind": "interactive"});
    let file = node
        .home
        .path()
        .join(format!(".claude/sessions/{name}.json"));
    fs::write(&file, record.to_string()).unwrap();
    (format!("claude:{id}"), file)
}
async fn receive(listener: &UnixListener) -> PeerFrame {
    let (mut stream, _) = timeout(Duration::from_secs(20), listener.accept())
        .await
        .expect("message arrives")
        .unwrap();
    transport::read_frame(&mut stream).await.unwrap()
}
async fn nothing_arrives(listener: &UnixListener, seconds: u64) {
    assert!(
        timeout(Duration::from_secs(seconds), listener.accept())
            .await
            .is_err(),
        "no message expected"
    );
}
async fn view(page: &AdminPage, id: &str) -> Value {
    page.ok(json!({"method": "messages"})).await["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["message_id"] == id)
        .cloned()
        .unwrap()
}
async fn state_of(page: &AdminPage, id: &str) -> String {
    view(page, id).await["delivery"]["state"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn send(page: &AdminPage, session: &str, text: &str) -> String {
    let id = page
        .ok(json!({"method": "user_send", "session_id": session, "message": text}))
        .await["receipt"]["message_id"]
        .as_str()
        .unwrap()
        .to_owned();
    eventually("pending", async || {
        (state_of(page, &id).await == "pending").then_some(())
    })
    .await;
    id
}
/// An edit on one message with its current version.
async fn edit(page: &AdminPage, op: &str, id: &str, text: Option<&str>) -> (u16, Value) {
    let version = view(page, id).await["version"].clone();
    page.call(json!({"method": "edit_messages", "op": op,
        "items": [{"message_id": id, "version": version}], "text": text}))
        .await
}
fn content(frame: &PeerFrame) -> String {
    format!("{:?}", frame.message)
}

/* REQ-046: AC-3..AC-6, AC-10..AC-12, REQ-038: the user opens an edit on a
pending message (it is paused, counted as waiting, kept paused and unsent
across a restart), saves new text (delivered once, same id, the old text
kept in the store and not delivered), cancels another (its text delivered
once), and deletes a third (never delivered, also after a restart). A stale
version is a conflict; the control socket and agents' messages are
refused; a delivered message says why it cannot change; a paused message
whose session ends is refused. */
#[tokio::test]
async fn the_user_edits_cancels_and_deletes_unread_messages() {
    let (_sockets, dir) = private_dir();
    let inbox = dir.join("dev.sock");
    closed_inbox(&inbox);
    let mut a = Node::new("a", None);
    let (dev, _) = add_session(&a, "mono-dev-1", &inbox);
    let gone_inbox = dir.join("qa.sock");
    closed_inbox(&gone_inbox);
    let (qa, qa_record) = add_session(&a, "mono-qa-1", &gone_inbox);
    a.start().await;
    let page = AdminPage::open(&a).await;
    for session in [&dev, &qa] {
        eventually("the session", async || {
            page.ok(json!({"method": "list", "sender": null, "project": null}))
                .await["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["session_id"] == session.as_str())
                .then_some(())
        })
        .await;
    }
    let edited = send(&page, &dev, "first draft").await;
    let cancelled = send(&page, &dev, "keep this text").await;
    let deleted = send(&page, &dev, "never mind").await;
    let change = view(&page, &edited).await["change"].clone();
    assert_eq!(change, json!({"edit": true, "delete": true}), "{change}");

    // AC-11: only the admin page.
    let version = view(&page, &edited).await["version"]
        .as_str()
        .unwrap()
        .to_owned();
    let refused = a
        .rpc(Request::EditMessages {
            op: session_bridge::edit::Op::Open,
            items: vec![EditItem {
                message_id: edited.parse().unwrap(),
                version: version.clone(),
            }],
            text: None,
        })
        .await;
    assert!(matches!(refused, Reply::Error { .. }), "{refused:?}");
    // AC-12: a stale version changes nothing.
    let (status, _) = page
        .call(json!({"method": "edit_messages", "op": "open",
            "items": [{"message_id": edited, "version": "0000000000000000"}]}))
        .await;
    assert_eq!(status, 409);
    assert_eq!(state_of(&page, &edited).await, "pending");

    for id in [&edited, &cancelled] {
        let (status, opened) = edit(&page, "open", id, None).await;
        assert_eq!(status, 200, "{opened}");
        assert_eq!(
            opened["copies"][0]["view"]["delivery"]["state"], "paused",
            "{opened}"
        );
    }
    let (_, removed) = edit(&page, "delete", &deleted, None).await;
    assert_eq!(
        removed["copies"][0]["view"]["delivery"]["reason"],
        "removed by the user"
    );
    let waiting = page.ok(json!({"method": "waiting"})).await;
    assert_eq!(
        waiting["waiting"][&dev]["count"], 2,
        "paused messages wait (AC-15): {waiting}"
    );
    // The version shown before the open is stale now (AC-12).
    let (status, _) = page
        .call(json!({"method": "edit_messages", "op": "save", "text": "x",
            "items": [{"message_id": edited, "version": version}]}))
        .await;
    assert_eq!(status, 409);

    // AC-3, AC-6: a restart keeps them paused or removed; nothing is sent.
    a.stop().await;
    a.start().await;
    let page = AdminPage::open(&a).await;
    let listener = open_inbox(&inbox);
    assert_eq!(state_of(&page, &edited).await, "paused");
    nothing_arrives(&listener, 5).await;

    // AC-4: save delivers the new text once, under the same id.
    let (status, saved) = edit(&page, "save", &edited, Some("second draft")).await;
    assert_eq!(status, 200, "{saved}");
    let frame = receive(&listener).await;
    assert!(
        content(&frame).contains("second draft") && !content(&frame).contains("first draft"),
        "{frame:?}"
    );
    assert!(content(&frame).contains(&edited), "the same message id");
    let shown = view(&page, &edited).await;
    assert_eq!(shown["edited"], true);
    assert_eq!(shown["message"], "second draft");
    let history = fs::read_to_string(a.data().join("history.jsonl")).unwrap();
    assert!(
        history.contains("first draft") && history.contains("\"previous\""),
        "the old text is kept"
    );
    // AC-5: cancel delivers the original text once.
    edit(&page, "cancel", &cancelled, None).await;
    let frame = receive(&listener).await;
    assert!(content(&frame).contains("keep this text"), "{frame:?}");
    nothing_arrives(&listener, 4).await;

    // AC-10: a message in Claude's inbox cannot change, and says why.
    eventually("queued", async || {
        (state_of(&page, &edited).await == "queued").then_some(())
    })
    .await;
    let reason = view(&page, &edited).await["change"]["reason"].clone();
    assert_eq!(reason, "in Claude's inbox; Claude cannot take it back");
    let (status, not_now) = edit(&page, "open", &edited, None).await;
    assert_eq!(status, 200);
    assert_eq!(
        not_now["copies"][0]["reason"],
        "in Claude's inbox; Claude cannot take it back"
    );

    // AC-11: an agent's message is not the user's to change.
    let Reply::Receipt { receipt } = a
        .rpc(Request::Send {
            sender: dev.clone(),
            session_id: qa.clone(),
            message: "agent".into(),
            project: None,
        })
        .await
    else {
        panic!("not sent")
    };
    let (_, agent) = edit(&page, "open", &receipt.message_id.to_string(), None).await;
    assert_eq!(agent["result"], "error", "{agent}");
    assert!(
        agent["message"]
            .as_str()
            .unwrap()
            .contains("the user's own"),
        "{agent}"
    );

    // REQ-038: a paused message whose session ends is refused.
    let waiting_for_qa = send(&page, &qa, "for qa").await;
    edit(&page, "open", &waiting_for_qa, None).await;
    fs::remove_file(qa_record).unwrap();
    eventually("refused", async || {
        let delivery = view(&page, &waiting_for_qa).await["delivery"].clone();
        (delivery["state"] == "refused").then_some(delivery)
    })
    .await;
    let delivery = view(&page, &waiting_for_qa).await["delivery"].clone();
    assert!(
        delivery["reason"].as_str().unwrap().contains("has ended"),
        "{delivery}"
    );
    a.stop().await;
}

/* REQ-046: AC-13: editing a channel post sent to three sessions, one
already in its inbox, changes the two others and returns the third with
its reason. */
#[tokio::test]
async fn a_channel_post_is_edited_in_every_unread_copy() {
    let (_sockets, dir) = private_dir();
    let mut a = Node::new("a", None);
    let mut sessions = Vec::new();
    for name in ["mono-one-1", "mono-two-1"] {
        let path = dir.join(format!("{name}.sock"));
        closed_inbox(&path);
        sessions.push(add_session(&a, name, &path).0);
    }
    let reading = dir.join("three.sock");
    let listener = open_inbox(&reading);
    sessions.push(add_session(&a, "mono-three-1", &reading).0);
    a.start().await;
    let page = AdminPage::open(&a).await;
    eventually("three sessions", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        (listed["sessions"].as_array().unwrap().len() >= 3).then_some(())
    })
    .await;
    page.ok(
        json!({"method": "channel_send", "project": "mono", "message": "@channel check the build"}),
    )
    .await;
    receive(&listener).await;
    let copies: Vec<Value> = eventually("three copies", async || {
        let all = page.ok(json!({"method": "messages"})).await["messages"]
            .as_array()
            .unwrap()
            .clone();
        let copies: Vec<Value> = all
            .into_iter()
            .filter(|m| {
                m["message"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("check the build")
            })
            .collect();
        (copies.len() == 3
            && copies
                .iter()
                .filter(|c| c["delivery"]["state"] == "pending")
                .count()
                == 2)
            .then_some(copies)
    })
    .await;
    let items: Vec<Value> = copies
        .iter()
        .map(|c| json!({"message_id": c["message_id"], "version": c["version"]}))
        .collect();
    let opened = page
        .ok(json!({"method": "edit_messages", "op": "open", "items": items}))
        .await;
    let results = opened["copies"].as_array().unwrap();
    assert_eq!(results.len(), 3, "{opened}");
    assert_eq!(
        results
            .iter()
            .filter(|c| c["view"]["delivery"]["state"] == "paused")
            .count(),
        2,
        "{opened}"
    );
    let unchanged: Vec<&Value> = results
        .iter()
        .filter(|c| c.get("reason").is_some())
        .collect();
    assert_eq!(unchanged.len(), 1, "{opened}");
    assert_eq!(
        unchanged[0]["reason"],
        "in Claude's inbox; Claude cannot take it back"
    );
    a.stop().await;
}
