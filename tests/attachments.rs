//! Images from the user (REQ-051) through the admin page and the daemon:
//! upload in chunks, sends with reference lines, refusals, deletion and
//! retention. Unix only: sessions are fake Claude inboxes.
#![cfg(unix)]
use data_encoding::BASE64;
use serde_json::{Value, json};
use session_bridge::{
    attachments::{
        CHUNK_MAX, Client, KEEP_SECONDS, UPLOAD_SECONDS,
        store::{Attachments, NewUpload},
    },
    protocol::{Reply, Request},
    transport::{self, PeerFrame},
};
use sha2::{Digest, Sha256};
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
        .prefix("sb-at-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    (sockets, dir)
}
fn inbox(path: &Path) -> UnixListener {
    let listener = UnixListener::bind(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    listener
}
fn add_session(node: &Node, name: &str, inbox: &Path) -> String {
    let id = Uuid::new_v4();
    let record = json!({"pid": std::process::id(), "sessionId": id, "cwd": "/work/mono",
        "messagingSocketPath": inbox, "name": name, "status": "idle", "kind": "interactive"});
    fs::write(
        node.home
            .path()
            .join(format!(".claude/sessions/{name}.json")),
        record.to_string(),
    )
    .unwrap();
    format!("claude:{id}")
}
async fn receive(listener: &UnixListener) -> String {
    let (mut stream, _) = timeout(Duration::from_secs(20), listener.accept())
        .await
        .expect("message arrives")
        .unwrap();
    let frame: PeerFrame = transport::read_frame(&mut stream).await.unwrap();
    frame.message.unwrap().content
}
/// A PNG of noise, so it compresses badly and spans several chunks.
fn noisy_png(width: u32, height: u32, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).max(1);
    let image = image::RgbaImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        image::Rgba(state.to_le_bytes())
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}
fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn chunk(bytes: &[u8], index: usize) -> String {
    let size = CHUNK_MAX as usize;
    BASE64.encode(&bytes[index * size..((index + 1) * size).min(bytes.len())])
}
async fn begin(page: &AdminPage, bytes: &[u8], name: &str) -> (String, usize) {
    let begun = page
        .ok(
            json!({"method": "attachment_begin", "name": name, "mime": "image/png",
            "size": bytes.len(), "sha256": hex(bytes), "client_id": Uuid::new_v4()}),
        )
        .await;
    assert_eq!(begun["result"], "attachment_begin", "{begun}");
    assert_eq!(begun["chunk_max"], CHUNK_MAX);
    assert_eq!(begun["expires_in"], UPLOAD_SECONDS);
    let total = begun["total"].as_u64().unwrap() as usize;
    assert_eq!(total, bytes.len().div_ceil(CHUNK_MAX as usize));
    (begun["upload_id"].as_str().unwrap().to_owned(), total)
}
/// Uploads `bytes` in order; the stored image.
async fn upload(page: &AdminPage, bytes: &[u8], name: &str) -> Value {
    let (upload_id, total) = begin(page, bytes, name).await;
    for index in 0..total {
        page.ok(json!({"method": "attachment_chunk", "upload_id": upload_id,
            "index": index, "data": chunk(bytes, index)}))
            .await;
    }
    page.ok(json!({"method": "attachment_finish", "upload_id": upload_id}))
        .await["attachment"]
        .clone()
}
async fn error(page: &AdminPage, body: Value) -> String {
    let (status, reply) = page.call(body.clone()).await;
    assert_eq!(status, 200, "{body} -> {reply}");
    assert_eq!(reply["result"], "error", "{body} -> {reply}");
    reply["message"].as_str().unwrap().to_owned()
}
async fn view(page: &AdminPage, id: &str) -> Value {
    page.ok(json!({"method": "messages"})).await["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["message_id"] == id)
        .cloned()
        .expect("message listed")
}
/// The reference lines of a delivered text, and the paths they name.
fn reference_paths(content: &str) -> Vec<PathBuf> {
    content
        .split("\\n")
        .filter_map(|line| line.strip_prefix("Attached image: "))
        .map(|rest| rest.split('"').next().unwrap())
        .map(|line| PathBuf::from(line.rsplit_once(" (").unwrap().0))
        .collect()
}

/* REQ-051: AC-5: An upload in chunks out of order with a repeated chunk
gives a stored image with its type, size and dimensions; a chunk with other
bytes, a wrong index and a finish before every chunk are refused. */
#[tokio::test]
async fn uploads_in_chunks_in_any_order() {
    let (_sockets, dir) = private_dir();
    let _listener = inbox(&dir.join("a.sock"));
    let mut a = Node::new("a", Some(&dir.join("a.sock")));
    a.start().await;
    let page = AdminPage::open(&a).await;
    let bytes = noisy_png(120, 100, 1);
    let (upload_id, total) = begin(&page, &bytes, "IMG 1.png").await;
    assert!(total >= 2, "{total}");
    let last = total - 1;
    page.ok(json!({"method": "attachment_chunk", "upload_id": upload_id,
        "index": last, "data": chunk(&bytes, last)}))
        .await;
    // The same bytes again change nothing; other bytes are refused.
    let again = page
        .ok(json!({"method": "attachment_chunk", "upload_id": upload_id,
            "index": last, "data": chunk(&bytes, last)}))
        .await;
    assert_eq!(again["received"], 1);
    let last_len = bytes.len() - last * CHUNK_MAX as usize;
    assert_eq!(
        error(
            &page,
            json!({"method": "attachment_chunk", "upload_id": upload_id,
            "index": last, "data": BASE64.encode(&vec![0u8; last_len])})
        )
        .await,
        format!("Chunk {last} was already sent with other bytes")
    );
    assert!(
        error(
            &page,
            json!({"method": "attachment_chunk", "upload_id": upload_id,
            "index": 0, "data": BASE64.encode(b"short")})
        )
        .await
        .starts_with("Chunk 0 must be 32768 bytes")
    );
    assert!(
        error(
            &page,
            json!({"method": "attachment_chunk", "upload_id": upload_id,
            "index": total, "data": chunk(&bytes, 0)})
        )
        .await
        .contains("outside this upload")
    );
    let missing = error(
        &page,
        json!({"method": "attachment_finish", "upload_id": upload_id}),
    )
    .await;
    assert!(missing.starts_with("Chunks missing: 0"), "{missing}");
    // The refused finish dropped nothing: the rest completes the upload.
    for index in 0..last {
        page.ok(json!({"method": "attachment_chunk", "upload_id": upload_id,
            "index": index, "data": chunk(&bytes, index)}))
            .await;
    }
    let attachment = page
        .ok(json!({"method": "attachment_finish", "upload_id": upload_id}))
        .await["attachment"]
        .clone();
    assert_eq!(attachment["mime"], "image/png");
    assert_eq!(
        (attachment["width"].as_u64(), attachment["height"].as_u64()),
        (Some(120), Some(100))
    );
    assert_eq!(attachment["name"], "IMG_1.png");
    assert!(attachment["bytes"].as_u64().unwrap() > 0);
    // A finished upload is gone; a wrong digest is refused at finish.
    assert!(
        error(
            &page,
            json!({"method": "attachment_finish", "upload_id": upload_id})
        )
        .await
        .contains("unknown or has expired")
    );
    let small = noisy_png(4, 4, 2);
    let begun = page
        .ok(
            json!({"method": "attachment_begin", "name": "x.png", "mime": "image/png",
            "size": small.len(), "sha256": "00".repeat(32)}),
        )
        .await;
    let id = begun["upload_id"].as_str().unwrap();
    page.ok(
        json!({"method": "attachment_chunk", "upload_id": id, "index": 0,
        "data": BASE64.encode(&small)}),
    )
    .await;
    assert!(
        error(
            &page,
            json!({"method": "attachment_finish", "upload_id": id})
        )
        .await
        .contains("SHA-256")
    );
    a.stop().await;
}

/* REQ-051: AC-5: An unfinished upload is gone 10 minutes after it began,
with its staging file; a cancel drops one at once and frees its slot. */
#[test]
fn unfinished_uploads_expire_and_cancel() {
    let data = tempfile::tempdir().unwrap();
    let store = Attachments::open(data.path()).unwrap();
    let bytes = noisy_png(4, 4, 3);
    let begin = |at: u64| {
        store
            .begin(
                Client::Admin,
                NewUpload {
                    client_id: None,
                    name: "a.png",
                    mime: "image/png",
                    size: bytes.len() as u64,
                    sha256: &hex(&bytes),
                },
                at,
            )
            .map_err(|e| e.to_string())
    };
    let first = begin(1_000).unwrap();
    let staging = data.path().join("attachments/staging");
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 1);
    for _ in 0..3 {
        begin(1_000).unwrap();
    }
    assert_eq!(
        begin(1_000).unwrap_err(),
        "At most 4 images can be uploading at once"
    );
    store.cancel(Client::Admin, first.upload_id).unwrap();
    begin(1_000).unwrap();
    let late = store.chunk(
        Client::Admin,
        first.upload_id,
        0,
        &BASE64.encode(&bytes),
        1_001,
    );
    assert!(late.is_err());
    // Ten minutes on, every one of them is gone with its file.
    store.sweep(1_000 + UPLOAD_SECONDS).unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    let mut open = Vec::new();
    for _ in 0..4 {
        open.push(begin(1_000 + UPLOAD_SECONDS).unwrap());
    }
    // R-2: delete-all drops unfinished uploads too, at once.
    store.delete_all(1_000 + UPLOAD_SECONDS).unwrap();
    assert_eq!(fs::read_dir(&staging).unwrap().count(), 0);
    let gone = store.chunk(
        Client::Admin,
        open[0].upload_id,
        0,
        &BASE64.encode(&bytes),
        1_001 + UPLOAD_SECONDS,
    );
    assert!(gone.is_err());
    begin(1_001 + UPLOAD_SECONDS).unwrap();
}

/* REQ-051: AC-6: A direct message with two images is delivered once, with
the user's text and two reference lines whose files exist, are owner-only
and decode; the view lists the images without paths, with a thumbnail and
the full image in chunks. A channel post gives every recipient the same
lines. */
#[tokio::test]
async fn messages_carry_reference_lines() {
    let (_sockets, dir) = private_dir();
    let a_inbox = inbox(&dir.join("a.sock"));
    let mut a = Node::new("a", Some(&dir.join("a.sock")));
    let b_inbox = inbox(&dir.join("b.sock"));
    add_session(&a, "b-session", &dir.join("b.sock"));
    a.start().await;
    let page = AdminPage::open(&a).await;
    let first_bytes = noisy_png(90, 60, 4);
    let first = upload(&page, &first_bytes, "one.png").await;
    let second = upload(&page, &noisy_png(20, 30, 5), "two.png").await;
    let ids = [first["id"].clone(), second["id"].clone()];
    let sent = page
        .ok(json!({"method": "user_send", "session_id": a.session,
            "message": "Two screenshots", "attachments": ids}))
        .await;
    let message_id = sent["receipt"]["message_id"].as_str().unwrap().to_owned();
    let content = receive(&a_inbox).await;
    assert!(
        content.contains("Two screenshots\\n\\nAttached image: "),
        "{content}"
    );
    let paths = reference_paths(&content);
    assert_eq!(paths.len(), 2, "{content}");
    assert!(content.contains("(png, 90x60, "), "{content}");
    assert!(content.contains("(png, 20x30, "), "{content}");
    for path in &paths {
        assert!(path.starts_with(a.data().join("attachments")), "{path:?}");
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{path:?}");
        image::open(path).unwrap();
    }
    // Each image is bound to the saved message (REQ-051: bound in enqueue).
    let records: Value =
        serde_json::from_slice(&fs::read(a.data().join("attachments/attachments.json")).unwrap())
            .unwrap();
    for id in &ids {
        assert_eq!(
            records[id.as_str().unwrap()]["message_ids"],
            json!([message_id]),
            "{records}"
        );
    }
    let shown = view(&page, &message_id).await;
    assert_eq!(shown["message"], "Two screenshots");
    assert_eq!(shown["attachments"].as_array().unwrap().len(), 2);
    assert_eq!(shown["attachments"][0]["id"], ids[0]);
    assert!(!shown.to_string().contains("attachments/"), "{shown}");
    let thumb = page
        .ok(json!({"method": "attachment_thumb", "id": ids[0]}))
        .await;
    assert_eq!(thumb["mime"], "image/jpeg");
    image::load_from_memory(
        &BASE64
            .decode(thumb["data"].as_str().unwrap().as_bytes())
            .unwrap(),
    )
    .unwrap();
    let mut full = Vec::new();
    let mut index = 0;
    loop {
        let piece = page
            .ok(json!({"method": "attachment_read", "id": ids[0], "index": index}))
            .await;
        full.extend(
            BASE64
                .decode(piece["data"].as_str().unwrap().as_bytes())
                .unwrap(),
        );
        index += 1;
        if index >= piece["total"].as_u64().unwrap() {
            break;
        }
    }
    assert_eq!(full, fs::read(&paths[0]).unwrap());

    // A channel post: every recipient gets the same lines, one stored copy.
    let third = upload(&page, &noisy_png(10, 10, 6), "three.png").await;
    let posted = page
        .ok(json!({"method": "channel_send", "project": "mono",
            "message": "@channel see", "attachments": [third["id"]]}))
        .await;
    assert_eq!(posted["receipts"].as_array().unwrap().len(), 2, "{posted}");
    let to_a = receive(&a_inbox).await;
    let to_b = receive(&b_inbox).await;
    assert_eq!(reference_paths(&to_a), reference_paths(&to_b));
    assert_eq!(reference_paths(&to_a).len(), 1);
    let records: Value =
        serde_json::from_slice(&fs::read(a.data().join("attachments/attachments.json")).unwrap())
            .unwrap();
    let mut bound: Vec<String> = records[third["id"].as_str().unwrap()]["message_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let mut copies: Vec<String> = posted["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["message_id"].as_str().unwrap().to_owned())
        .collect();
    bound.sort();
    copies.sort();
    assert_eq!(bound, copies, "every copy bound once");
    // Text only, as before; images only, with an empty text.
    let fourth = upload(&page, &noisy_png(8, 8, 7), "four.png").await;
    page.ok(
        json!({"method": "user_send", "session_id": a.session, "message": "",
        "attachments": [fourth["id"]]}),
    )
    .await;
    let only = receive(&a_inbox).await;
    assert!(
        only.contains("Content (JSON string): \"Attached image: "),
        "{only}"
    );
    assert!(
        !error(
            &page,
            json!({"method": "user_send", "session_id": a.session, "message": ""})
        )
        .await
        .is_empty()
    );
    a.stop().await;
}

/* REQ-051: AC-7: The control socket cannot upload or attach; an image is
sent with one message only; an image of another client or an unknown one
is refused, and nothing is sent. */
#[tokio::test]
async fn only_the_page_attaches_each_image_once() {
    let (_sockets, dir) = private_dir();
    let a_inbox = inbox(&dir.join("a.sock"));
    let mut a = Node::new("a", Some(&dir.join("a.sock")));
    a.start().await;
    let page = AdminPage::open(&a).await;
    let bytes = noisy_png(6, 6, 8);
    for request in [
        Request::AttachmentBegin {
            name: "a.png".into(),
            mime: "image/png".into(),
            size: bytes.len() as u64,
            sha256: hex(&bytes),
            client_id: None,
        },
        Request::AttachmentThumb { id: Uuid::nil() },
        Request::AttachmentsUsage,
    ] {
        match a.rpc(request).await {
            Reply::Error { message } => {
                assert_eq!(
                    message,
                    "Only the admin page or an allowed phone uploads and reads images"
                )
            }
            other => panic!("Control socket allowed an image call: {other:?}"),
        }
    }
    let image = upload(&page, &bytes, "a.png").await;
    page.ok(
        json!({"method": "user_send", "session_id": a.session, "message": "first",
        "attachments": [image["id"]]}),
    )
    .await;
    receive(&a_inbox).await;
    let twice = error(
        &page,
        json!({"method": "user_send", "session_id": a.session,
        "message": "second", "attachments": [image["id"]]}),
    )
    .await;
    assert!(twice.contains("already sent"), "{twice}");
    let unknown = error(
        &page,
        json!({"method": "user_send", "session_id": a.session,
        "message": "third", "attachments": [Uuid::new_v4()]}),
    )
    .await;
    assert!(unknown.contains("unknown"), "{unknown}");
    let five: Vec<Uuid> = (0..5).map(|_| Uuid::new_v4()).collect();
    assert!(
        error(
            &page,
            json!({"method": "user_send", "session_id": a.session,
            "message": "five", "attachments": five})
        )
        .await
        .contains("At most 4")
    );
    // A refused send gives its images back: the same image goes with the next.
    let kept = upload(&page, &noisy_png(5, 5, 9), "b.png").await;
    error(
        &page,
        json!({"method": "user_send", "session_id": "claude:00000000-0000-0000-0000-000000000000",
        "message": "nobody", "attachments": [kept["id"]]}),
    )
    .await;
    page.ok(
        json!({"method": "user_send", "session_id": a.session, "message": "retry",
        "attachments": [kept["id"]]}),
    )
    .await;
    assert!(receive(&a_inbox).await.contains("retry"));
    let usage = page.ok(json!({"method": "attachments_usage"})).await;
    assert_eq!(usage["count"], 2, "{usage}");
    assert!(usage["bytes"].as_u64().unwrap() > 0);
    a.stop().await;
}

/* REQ-051: AC-9, S-4, R-2: Deleting a message deletes its images and the
view says so; delete-all removes the rest, the messages keep their text. */
#[tokio::test]
async fn deleting_a_message_deletes_its_images() {
    let (_sockets, dir) = private_dir();
    let a_inbox = inbox(&dir.join("a.sock"));
    let mut a = Node::new("a", Some(&dir.join("a.sock")));
    // Nobody listens on this one: a message to it stays pending.
    drop(std::os::unix::net::UnixListener::bind(dir.join("closed.sock")).unwrap());
    let waiting = add_session(&a, "waiting", &dir.join("closed.sock"));
    a.start().await;
    let page = AdminPage::open(&a).await;
    let image = upload(&page, &noisy_png(7, 7, 10), "a.png").await;
    let sent = page
        .ok(
            json!({"method": "user_send", "session_id": waiting, "message": "later",
            "attachments": [image["id"]]}),
        )
        .await;
    let id = sent["receipt"]["message_id"].as_str().unwrap().to_owned();
    let stored: Vec<PathBuf> = fs::read_dir(a.data().join("attachments"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().contains(image["id"].as_str().unwrap()))
        .collect();
    assert_eq!(stored.len(), 2, "image and thumbnail: {stored:?}");
    let pending = async || {
        eventually("pending", async || {
            let shown = view(&page, &id).await;
            (shown["delivery"]["state"] == "pending").then(|| shown["version"].clone())
        })
        .await
    };
    // REQ-046 with images: an edit is checked with the reference lines, so
    // an image-only text may be empty and a long one is refused.
    let version = pending().await;
    let opened = page
        .ok(json!({"method": "edit_messages", "op": "open",
            "items": [{"message_id": id, "version": version}]}))
        .await;
    let version = opened["copies"][0]["view"]["version"].clone();
    let refused = error(
        &page,
        json!({"method": "edit_messages", "op": "save",
        "text": "x".repeat(15_990), "items": [{"message_id": id, "version": version}]}),
    )
    .await;
    assert!(!refused.is_empty());
    page.ok(json!({"method": "edit_messages", "op": "save", "text": "",
        "items": [{"message_id": id, "version": version}]}))
        .await;
    let version = pending().await;
    assert_eq!(view(&page, &id).await["message"], "");
    page.ok(json!({"method": "edit_messages", "op": "delete",
        "items": [{"message_id": id, "version": version}]}))
        .await;
    assert!(stored.iter().all(|p| !p.exists()), "{stored:?}");
    let shown = view(&page, &id).await;
    assert_eq!(shown["attachments"][0]["removed"], "deleted", "{shown}");
    assert!(
        error(
            &page,
            json!({"method": "attachment_thumb", "id": image["id"]})
        )
        .await
        .contains("Image removed")
    );

    let other = upload(&page, &noisy_png(7, 7, 11), "b.png").await;
    let sent = page
        .ok(
            json!({"method": "user_send", "session_id": a.session, "message": "kept text",
            "attachments": [other["id"]]}),
        )
        .await;
    receive(&a_inbox).await;
    let after = page.ok(json!({"method": "attachments_delete_all"})).await;
    assert_eq!(
        (after["count"].as_u64(), after["bytes"].as_u64()),
        (Some(0), Some(0))
    );
    let shown = view(&page, sent["receipt"]["message_id"].as_str().unwrap()).await;
    assert_eq!(shown["message"], "kept text");
    assert_eq!(shown["attachments"][0]["removed"], "deleted");
    a.stop().await;
}

/* REQ-051: AC-9, R-1: 30 days after its message (an injected clock) an
image's files are gone and its view says it expired; an image never sent
is forgotten after an hour. */
#[test]
fn images_expire_thirty_days_after_their_message() {
    let data = tempfile::tempdir().unwrap();
    let store = Attachments::open(data.path()).unwrap();
    let stored = |seed: u32| {
        let bytes = noisy_png(5, 5, seed);
        let begun = store
            .begin(
                Client::Admin,
                NewUpload {
                    client_id: None,
                    name: "a.png",
                    mime: "image/png",
                    size: bytes.len() as u64,
                    sha256: &hex(&bytes),
                },
                100,
            )
            .unwrap();
        store
            .chunk(
                Client::Admin,
                begun.upload_id,
                0,
                &BASE64.encode(&bytes),
                100,
            )
            .unwrap();
        store.finish(Client::Admin, begun.upload_id, 100).unwrap()
    };
    let sent = stored(12);
    let unsent = stored(13);
    let attached = store.claim(Client::Admin, &[sent.id], 200).unwrap();
    store.bind(&[sent.id], &[Uuid::new_v4()]).unwrap();
    // A bound image is never given back.
    store.release(&[sent.id]).unwrap();
    assert!(store.claim(Client::Admin, &[sent.id], 300).is_err());
    let path = attached[0].path.clone();
    store.sweep(200 + KEEP_SECONDS - 1).unwrap();
    assert!(path.exists());
    assert_eq!(store.views(&[unsent.id]), Vec::new());
    store.sweep(200 + KEEP_SECONDS).unwrap();
    assert!(!path.exists());
    let view = &store.views(&[sent.id])[0];
    assert_eq!(
        view.removed,
        Some(session_bridge::attachments::Removed::Expired)
    );
    // Kept across a restart.
    let reopened = Attachments::open(data.path()).unwrap();
    assert_eq!(reopened.views(&[sent.id])[0].removed, view.removed);
}
