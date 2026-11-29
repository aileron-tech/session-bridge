//! Messages between sessions on two paired bridges. Unix only: the recipient
//! sessions are fake Claude inboxes on Unix sockets.
#![cfg(unix)]
use session_bridge::{
    domain::Delivery,
    protocol::{Reply, Request},
    transport::{self, PeerFrame},
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use tokio::{net::UnixListener, time::timeout};
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, PROJECT, eventually};

fn inbox(dir: &Path, name: &str) -> (UnixListener, std::path::PathBuf) {
    let path = dir.join(name);
    let listener = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    (listener, path)
}
async fn receive(listener: &UnixListener) -> String {
    let (mut stream, _) = timeout(Duration::from_secs(20), listener.accept())
        .await
        .expect("message arrives")
        .unwrap();
    let frame: PeerFrame = transport::read_frame(&mut stream).await.unwrap();
    frame.message.unwrap().content
}
async fn send(from: &Node, to: &str, text: &str) -> (Uuid, Delivery) {
    match from
        .rpc(Request::Send {
            sender: from.session.clone(),
            session_id: to.into(),
            message: text.into(),
            project: Some(PROJECT.into()),
        })
        .await
    {
        Reply::Receipt { receipt } => (receipt.message_id, receipt.delivery),
        other => panic!("Send failed: {other:?}"),
    }
}
async fn delivery(node: &Node, id: Uuid) -> Delivery {
    match node.rpc(Request::Status).await {
        Reply::Status { messages, .. } => {
            messages
                .into_iter()
                .find(|m| m.message_id == id)
                .expect("receipt")
                .delivery
        }
        other => panic!("{other:?}"),
    }
}
struct Pair {
    a: Node,
    b: Node,
    a_inbox: UnixListener,
    b_inbox: UnixListener,
    _sockets: tempfile::TempDir,
}
async fn paired(port_b: u16) -> Pair {
    let sockets = tempfile::Builder::new()
        .prefix("sb-in-")
        .tempdir_in("/tmp")
        .unwrap();
    // Claude's socket directory must be private, as in the routing harness.
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let (a_inbox, a_path) = inbox(&dir, "a.sock");
    let (b_inbox, b_path) = inbox(&dir, "b.sock");
    let (mut a, mut b) = (Node::new("a", Some(&a_path)), Node::new("b", Some(&b_path)));
    a.start().await;
    b.start().await;
    a.network_on(0).await;
    let port_b = b.network_on(port_b).await;
    a.pair_with(&b, &format!("127.0.0.1:{port_b}")).await;
    Pair {
        a,
        b,
        a_inbox,
        b_inbox,
        _sockets: sockets,
    }
}

/* REQ-017: A session lists and messages a session on the paired laptop; the
reply comes back; delivery states travel back to the sender. */
/* REQ-042: A session waiting on the paired laptop is listed with what it
waits for. */
#[tokio::test]
async fn sessions_message_across_paired_bridges() {
    let mut p = paired(0).await;
    let (sessions, unavailable) = p.a.sessions().await;
    assert!(unavailable.is_empty(), "{unavailable:?}");
    let remote = sessions
        .iter()
        .find(|s| s.session_id == p.b.session)
        .expect("remote session listed");
    assert_eq!(remote.host.as_deref(), Some(p.b.label.as_str()));
    let local = sessions
        .iter()
        .find(|s| s.session_id == p.a.session)
        .unwrap();
    assert_eq!(local.host, None);

    let (id, first) = send(&p.a, &p.b.session, "Cross-laptop finding").await;
    assert!(
        matches!(
            first,
            Delivery::Forwarded { .. } | Delivery::Queued | Delivery::Dispatching
        ),
        "{first:?}"
    );
    let content = receive(&p.b_inbox).await;
    assert!(content.contains("Cross-laptop finding"), "{content}");
    assert!(
        content.contains(&format!("From: {} / {PROJECT}", p.a.label)),
        "{content}"
    );
    eventually("queued status from the other host", async || {
        (delivery(&p.a, id).await == Delivery::Queued).then_some(())
    })
    .await;

    let (reply_id, _) = send(&p.b, &p.a.session, "Reply from b").await;
    let content = receive(&p.a_inbox).await;
    assert!(content.contains("Reply from b"), "{content}");
    assert!(
        content.contains(&format!("From: {} /", p.b.label)),
        "{content}"
    );
    eventually("queued reply", async || {
        (delivery(&p.b, reply_id).await == Delivery::Queued).then_some(())
    })
    .await;

    // REQ-042: a session waiting on the other laptop shows what it waits for.
    let records = p.b.home.path().join(".claude/sessions");
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(records.join("me.json")).unwrap()).unwrap();
    record["status"] = "waiting".into();
    record["waitingFor"] = " plan\napproval ".into();
    fs::write(records.join("me.tmp"), serde_json::to_vec(&record).unwrap()).unwrap();
    fs::rename(records.join("me.tmp"), records.join("me.json")).unwrap();
    let label = eventually("the remote waiting label", async || {
        let (sessions, _) = p.a.sessions().await;
        sessions
            .into_iter()
            .find(|s| s.session_id == p.b.session)?
            .waiting_for
    })
    .await;
    assert_eq!(label, "plan approval");
    p.a.stop().await;
    p.b.stop().await;
}

/* REQ-020: A-1 M-4, M-7: in this laptop's channel, a message to a session
on the paired laptop shows that session as a party that has not ended, and
the line links to the pair's chat. */
#[tokio::test]
async fn a_paired_laptops_session_is_not_shown_ended() {
    let mut p = paired(0).await;
    let (sessions, _) = p.a.sessions().await;
    assert!(sessions.iter().any(|s| s.session_id == p.b.session));
    send(&p.a, &p.b.session, "Across the laptops").await;
    receive(&p.b_inbox).await;
    let page = AdminPage::open(&p.a).await;
    let reply = page
        .ok(serde_json::json!({"method": "channel_page", "project": PROJECT}))
        .await;
    let line = reply["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["text"] == "Across the laptops")
        .unwrap_or_else(|| panic!("no line: {reply}"))
        .clone();
    assert!(line["recipients"][0].get("ended").is_none(), "{line}");
    assert!(line["sender"].get("ended").is_none(), "{line}");
    assert!(line["pair"].is_object(), "{line}");
    p.a.stop().await;
    p.b.stop().await;
}

/* REQ-017: A message to a laptop that is away stays pending and is delivered
once that bridge returns; the receiving bridge never delivers it twice. */
#[tokio::test]
async fn pending_until_the_other_laptop_returns() {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut p = paired(port).await;
    p.a.sessions().await;
    p.b.stop().await;
    let (_, unavailable) = p.a.sessions().await;
    assert_eq!(unavailable, [p.b.label.clone()]);
    let (id, first) = send(&p.a, &p.b.session, "While you were away").await;
    assert!(
        matches!(first, Delivery::Pending { .. } | Delivery::Dispatching),
        "{first:?}"
    );
    eventually("pending reason", async || {
        matches!(delivery(&p.a, id).await, Delivery::Pending { ref reason } if reason.contains("unreachable"))
            .then_some(())
    })
    .await;
    p.b.start().await;
    let content = receive(&p.b_inbox).await;
    assert!(content.contains("While you were away"));
    eventually("queued after return", async || {
        (delivery(&p.a, id).await == Delivery::Queued).then_some(())
    })
    .await;
    assert!(
        timeout(Duration::from_secs(4), p.b_inbox.accept())
            .await
            .is_err(),
        "delivered once"
    );
    p.a.stop().await;
    p.b.stop().await;
}

/* REQ-017: After the other laptop unpairs, its sessions disappear and a send is
refused there, not retried. */
#[tokio::test]
async fn unpaired_host_refuses_messages() {
    let mut p = paired(0).await;
    p.a.sessions().await;
    match p
        .b
        .rpc(Request::Unpair {
            host: p.a.label.clone(),
        })
        .await
    {
        Reply::Unpaired { host } => assert_eq!(host, p.a.label),
        other => panic!("{other:?}"),
    }
    let (sessions, unavailable) = p.a.sessions().await;
    assert!(!sessions.iter().any(|s| s.session_id == p.b.session));
    assert_eq!(unavailable, [p.b.label.clone()]);
    let (id, _) = send(&p.a, &p.b.session, "Should be refused").await;
    eventually("refused", async || {
        matches!(delivery(&p.a, id).await, Delivery::Refused { ref reason } if reason.contains("not paired"))
            .then_some(())
    })
    .await;
    p.a.stop().await;
    p.b.stop().await;
}

/* REQ-017: With networking off a message waits and goes out once it is back on;
after this laptop unpairs the other one, a send is refused here. */
#[tokio::test]
async fn network_off_waits_and_local_unpair_refuses() {
    let mut p = paired(0).await;
    p.a.sessions().await;
    p.a.rpc(Request::Network {
        enabled: false,
        port: None,
        name: None,
        local_only: None,
    })
    .await;
    let (id, _) = send(&p.a, &p.b.session, "Sent while offline").await;
    eventually("pending while networking is off", async || {
        matches!(delivery(&p.a, id).await, Delivery::Pending { ref reason } if reason.contains("Networking is off"))
            .then_some(())
    })
    .await;
    p.a.network_on(0).await;
    assert!(receive(&p.b_inbox).await.contains("Sent while offline"));
    match p
        .a
        .rpc(Request::Unpair {
            host: p.b.label.clone(),
        })
        .await
    {
        Reply::Unpaired { host } => assert_eq!(host, p.b.label),
        other => panic!("{other:?}"),
    }
    let (id, _) = send(&p.a, &p.b.session, "After unpairing").await;
    eventually("refused after unpairing", async || {
        matches!(delivery(&p.a, id).await, Delivery::Refused { ref reason } if reason.contains("not paired with this laptop"))
            .then_some(())
    })
    .await;
    p.a.stop().await;
    p.b.stop().await;
}

/* REQ-051: AC-8, S-2: A message with an image to a paired laptop's session
is refused with the reason, and nothing is sent; a channel post with an
image that reaches one is refused the same way. */
#[tokio::test]
async fn images_to_a_paired_laptop_are_refused() {
    use serde_json::json;
    let mut p = paired(0).await;
    let page = AdminPage::open(&p.a).await;
    eventually("remote session listed", async || {
        let (sessions, _) = p.a.sessions().await;
        sessions
            .iter()
            .any(|s| s.session_id == p.b.session)
            .then_some(())
    })
    .await;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(3, 3, image::Rgba([1, 2, 3, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let digest: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&png)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let begun = page
        .ok(
            json!({"method": "attachment_begin", "name": "a.png", "mime": "image/png",
            "size": png.len(), "sha256": digest}),
        )
        .await;
    let upload_id = begun["upload_id"].clone();
    page.ok(
        json!({"method": "attachment_chunk", "upload_id": upload_id, "index": 0,
        "data": data_encoding::BASE64.encode(&png)}),
    )
    .await;
    let image = page
        .ok(json!({"method": "attachment_finish", "upload_id": upload_id}))
        .await["attachment"]["id"]
        .clone();
    let reason = format!(
        "Images to sessions on {} are not supported yet; nothing was sent.",
        p.b.label
    );
    for send in [
        json!({"method": "user_send", "session_id": p.b.session, "message": "look",
            "attachments": [image]}),
        json!({"method": "channel_send", "project": PROJECT, "message": "@channel look",
            "attachments": [image]}),
    ] {
        let (status, reply) = page.call(send.clone()).await;
        assert_eq!(status, 200, "{send} -> {reply}");
        assert_eq!(reply["result"], "error", "{reply}");
        assert_eq!(reply["message"], reason.as_str(), "{reply}");
    }
    assert!(
        timeout(Duration::from_secs(2), p.b_inbox.accept())
            .await
            .is_err(),
        "nothing reaches the paired laptop"
    );
    assert!(
        timeout(Duration::from_millis(200), p.a_inbox.accept())
            .await
            .is_err(),
        "a refused post reaches no local session either"
    );
    // The image was given back: it still goes with a local message.
    page.ok(
        json!({"method": "user_send", "session_id": p.a.session, "message": "here",
        "attachments": [image]}),
    )
    .await;
    assert!(receive(&p.a_inbox).await.contains("Attached image: "));
    p.a.stop().await;
    p.b.stop().await;
}
