// Unix only: these tests drive Unix sockets and the native Unix adapters.
#![cfg(unix)]
use serde_json::json;
use session_bridge::{
    domain::Delivery,
    protocol::{Receipt, Reply, Request},
    store::{self, Store},
    transport::{self, PeerContent, PeerFrame},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    net::UnixListener,
    process::{Child, Command},
    time::{sleep, timeout},
};
use uuid::Uuid;

#[path = "routing/scoping.rs"]
mod scoping;

/// How long a wait in these tests may take on a loaded machine before it
/// gives up (#14). An upper bound only: every wait ends as soon as its
/// condition holds. `SB_TEST_LIMIT` (seconds) overrides it.
fn limit() -> Duration {
    std::env::var("SB_TEST_LIMIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .map_or(Duration::from_secs(120), Duration::from_secs)
}
/// Polls `check` every 50 ms until it gives a value; panics with `what`
/// once [`limit`] has passed.
async fn eventually<T, F, Fut>(what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + limit();
    loop {
        if let Some(value) = check().await {
            return value;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("{what} (waited {:?})", limit());
        }
        sleep(Duration::from_millis(50)).await;
    }
}

struct Harness {
    home: tempfile::TempDir,
    control: PathBuf,
    sender_id: String,
    target_id: String,
    sender: UnixListener,
    target: Option<UnixListener>,
    target_path: PathBuf,
}
impl Harness {
    fn new() -> Self {
        let home = tempfile::Builder::new()
            .prefix("sb-test-")
            .tempdir_in("/tmp")
            .unwrap();
        let inbox = home.path().join("inboxes");
        store::ensure_private_dir(&inbox).unwrap();
        let records = home.path().join(".claude/sessions");
        fs::create_dir_all(&records).unwrap();
        let sender_uuid = Uuid::new_v4();
        let target_uuid = Uuid::new_v4();
        let sender_path = inbox.join("sender.sock");
        let target_path = inbox.join("target.sock");
        let sender = bind(&sender_path);
        let target = bind(&target_path);
        for (name, id, path) in [
            ("sender", sender_uuid, &sender_path),
            ("target", target_uuid, &target_path),
        ] {
            fs::write(records.join(format!("{name}.json")),serde_json::to_vec(&json!({"pid":std::process::id(),"sessionId":id,"cwd":"/work/mono","messagingSocketPath":path,"name":name,"status":"idle","kind":"interactive"})).unwrap()).unwrap();
        }
        Self {
            control: home.path().join(".local/state/session-bridge/control.sock"),
            home,
            sender_id: format!("claude:{sender_uuid}"),
            target_id: format!("claude:{target_uuid}"),
            sender,
            target: Some(target),
            target_path,
        }
    }
    /// Config and history (REQ-039).
    fn data(&self) -> PathBuf {
        self.home.path().join(".session-bridge")
    }
    /// The daemon command; with `state`, a bridge on its own state folder
    /// (SESSION_BRIDGE_STATE, REQ-021).
    fn command(&self, state: Option<&Path>) -> Command {
        fs::create_dir_all(self.home.path().join(".codex")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_session-bridge"));
        command
            .arg("daemon")
            .env("HOME", self.home.path())
            .env("CODEX_HOME", self.home.path().join(".codex"))
            .env("CLAUDE_CONFIG_DIR", self.home.path().join(".claude"))
            .env_remove("SESSION_BRIDGE_STATE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .kill_on_drop(true);
        if let Some(state) = state {
            command.env("SESSION_BRIDGE_STATE", state);
        }
        command
    }
    async fn start(&self) -> Child {
        self.start_with(None).await
    }
    async fn start_with(&self, state: Option<&Path>) -> Child {
        let control = state.map_or_else(|| self.control.clone(), |s| s.join("control.sock"));
        let mut child = self
            .command(state)
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        // The socket exists before startup ends, and a read waits at most
        // 10 s: a failed connect, write or read is retried until the daemon
        // answers, exits, or `limit` passes (#14). Health changes nothing.
        let deadline = tokio::time::Instant::now() + limit();
        loop {
            if let Ok(mut stream) = transport::connect(&control).await
                && transport::write_frame(&mut stream, &Request::Health)
                    .await
                    .is_ok()
                && let Ok(reply) = transport::read_frame::<Reply>(&mut stream).await
            {
                assert!(matches!(reply, Reply::Health { .. }));
                return child;
            }
            if let Some(status) = child.try_wait().unwrap() {
                panic!("Daemon exited: {status}");
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("Daemon did not start (waited {:?})", limit());
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
    async fn rpc(&self, request: Request) -> Reply {
        let mut stream = transport::connect(&self.control).await.unwrap();
        transport::write_frame(&mut stream, &request).await.unwrap();
        transport::read_frame(&mut stream).await.unwrap()
    }
    async fn send(&self, text: &str) -> Receipt {
        match self
            .rpc(Request::Send {
                sender: self.sender_id.clone(),
                session_id: self.target_id.clone(),
                message: text.into(),
                project: None,
            })
            .await
        {
            Reply::Receipt { receipt } => receipt,
            other => panic!("Unexpected reply {other:?}"),
        }
    }
    async fn wait_delivery(&self, id: Uuid, predicate: fn(&Delivery) -> bool) -> Delivery {
        eventually("Expected delivery status did not arrive", || async move {
            if let Reply::Status { messages, .. } = self.rpc(Request::Status).await
                && let Some(message) = messages.iter().find(|m| m.message_id == id)
                && predicate(&message.delivery)
            {
                return Some(message.delivery.clone());
            }
            None
        })
        .await
    }
}
fn bind(path: &Path) -> UnixListener {
    let listener = UnixListener::bind(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    listener
}
/* REQ-003: Stop the service with SIGTERM and wait for its exit, so a restart resumes from the durable store. */
async fn stop(child: &mut Child) {
    unsafe {
        libc::kill(child.id().unwrap() as i32, libc::SIGTERM);
    }
    timeout(limit(), child.wait()).await.unwrap().unwrap();
}
async fn receive(listener: &UnixListener) -> PeerFrame {
    let (mut stream, _) = timeout(limit(), listener.accept()).await.unwrap().unwrap();
    transport::read_frame(&mut stream).await.unwrap()
}

/* REQ-002: A native reply from a newly discovered peer stays available
while discovery is slow, rather than disappearing at the RPC deadline. */
#[tokio::test]
async fn peer_reply_waits_for_slow_discovery() {
    let h = Harness::new();
    let mut child = h.start().await;
    h.send("Open reply route").await;
    let sent = receive(h.target.as_ref().unwrap()).await;
    let route = PathBuf::from(sent.from.unwrap().strip_prefix("uds:").unwrap());
    let sessions = h.home.path().join(".claude/sessions");
    let fifo = sessions.join("blocked.json");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let (opened_tx, opened_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let writer = std::thread::spawn(move || {
        let file = std::fs::OpenOptions::new().write(true).open(fifo).unwrap();
        opened_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        drop(file);
    });
    let control = h.control.clone();
    let trigger = tokio::spawn(async move {
        let mut stream = transport::connect(&control).await.unwrap();
        transport::write_frame(
            &mut stream,
            &Request::List {
                sender: Some(format!("claude:{}", Uuid::new_v4())),
                project: None,
            },
        )
        .await
        .unwrap();
        transport::read_frame::<Reply>(&mut stream).await
    });
    timeout(Duration::from_secs(8), opened_rx)
        .await
        .unwrap()
        .unwrap();
    fs::remove_file(sessions.join("blocked.json")).unwrap();
    let peer_id = Uuid::new_v4();
    let peer_path = h.home.path().join("inboxes/new-peer.sock");
    let _peer = bind(&peer_path);
    fs::write(sessions.join("new-peer.json"), serde_json::to_vec(&json!({"pid":std::process::id(),"sessionId":peer_id,"cwd":"/work/mono","messagingSocketPath":peer_path,"name":"new-peer","status":"idle","kind":"interactive"})).unwrap()).unwrap();
    let frame = PeerFrame {
        kind: "user".into(),
        message: Some(PeerContent {
            role: "user".into(),
            content: "Reply after slow discovery".into(),
        }),
        from: Some(format!("uds:{}", peer_path.display())),
        uuid: Some(Uuid::new_v4().to_string()),
        msg_id: None,
        orig_msg_id: None,
        action: None,
        status: None,
        reason: None,
    };
    let mut expected = std::collections::BTreeSet::new();
    for _ in 0..140 {
        let mut frame = frame.clone();
        let id = Uuid::new_v4().to_string();
        expected.insert(id.clone());
        frame.uuid = Some(id);
        let mut stream = transport::connect(&route).await.unwrap();
        transport::write_frame(&mut stream, &frame).await.unwrap();
    }
    sleep(Duration::from_secs(9)).await;
    let status = timeout(Duration::from_secs(1), h.rpc(Request::Status)).await;
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    let result = timeout(Duration::from_secs(30), async {
        let mut received = std::collections::BTreeSet::new();
        for _ in 0..140 {
            let frame = receive(&h.sender).await;
            assert!(
                frame
                    .message
                    .as_ref()
                    .is_some_and(|m| m.content.contains("Reply after slow discovery"))
            );
            assert!(
                received.insert(frame.msg_id.or(frame.uuid).unwrap()),
                "duplicate reply"
            );
        }
        received
    })
    .await;
    let _ = trigger.await;
    stop(&mut child).await;
    assert!(
        matches!(status, Ok(Reply::Status { .. })),
        "status stalled while the peer queue was full"
    );
    assert_eq!(
        result.expect("peer replies were lost while discovery was blocked"),
        expected
    );
}

/* REQ-002: Native Claude replies reach the original sender through a stable route. */
/* REQ-004: Held delivery survives restart and is not retried or treated as approval. */
#[tokio::test]
async fn held_messages_and_reply_routes_survive_daemon_restart() {
    let h = Harness::new();
    let mut child = h.start().await;
    let receipt = h.send("Coordinate deploy timing").await;
    assert_eq!(receipt.delivery, Delivery::Queued);
    let sent = receive(h.target.as_ref().unwrap()).await;
    let reply_path = PathBuf::from(sent.from.as_ref().unwrap().strip_prefix("uds:").unwrap());
    let mut held = sent.clone();
    held.kind = "control".into();
    held.action = Some("peer_message_status".into());
    held.status = Some("held".into());
    held.reason = Some("Recipient approval".into());
    held.orig_msg_id = Some(receipt.message_id.to_string());
    held.from = Some(format!("uds:{}", h.target_path.display()));
    held.message = None;
    let mut stream = transport::connect(&reply_path).await.unwrap();
    transport::write_frame(&mut stream, &held).await.unwrap();
    drop(stream);
    h.wait_delivery(receipt.message_id, |d| matches!(d, Delivery::Held { .. }))
        .await;
    stop(&mut child).await;
    child = h.start().await;
    h.wait_delivery(receipt.message_id, |d| matches!(d, Delivery::Held { .. }))
        .await;
    assert!(
        timeout(
            Duration::from_millis(250),
            h.target.as_ref().unwrap().accept()
        )
        .await
        .is_err()
    );
    let reply = PeerFrame {
        kind: "user".into(),
        message: Some(PeerContent {
            role: "user".into(),
            content: "ACK: deploy after tests finish".into(),
        }),
        from: Some(format!("uds:{}", h.target_path.display())),
        uuid: Some(Uuid::new_v4().to_string()),
        msg_id: None,
        orig_msg_id: None,
        action: None,
        status: None,
        reason: None,
    };
    let mut stream = transport::connect(&reply_path).await.unwrap();
    transport::write_frame(&mut stream, &reply).await.unwrap();
    let delivered = receive(&h.sender).await;
    assert!(
        delivered
            .message
            .unwrap()
            .content
            .contains("ACK: deploy after tests finish")
    );
    stop(&mut child).await;
}

/* REQ-003: Unsent messages resume automatically after destination and daemon restart. */
#[tokio::test]
async fn pending_messages_recover_when_destination_returns() {
    let mut h = Harness::new();
    let mut child = h.start().await;
    drop(h.target.take());
    let receipt = h.send("Preserve this pending finding").await;
    assert!(matches!(receipt.delivery, Delivery::Pending { .. }));
    stop(&mut child).await;
    child = h.start().await;
    fs::remove_file(&h.target_path).unwrap();
    h.target = Some(bind(&h.target_path));
    let delivered = receive(h.target.as_ref().unwrap()).await;
    assert!(
        delivered
            .message
            .unwrap()
            .content
            .contains("Preserve this pending finding")
    );
    h.wait_delivery(receipt.message_id, |d| matches!(d, Delivery::Queued))
        .await;
    assert!(
        timeout(
            Duration::from_millis(250),
            h.target.as_ref().unwrap().accept()
        )
        .await
        .is_err()
    );
    stop(&mut child).await;
}

/* REQ-038: A message waiting for a session that ends is refused, and is not delivered when the session id returns. */
#[tokio::test]
async fn pending_message_to_an_ended_session_is_refused() {
    let mut h = Harness::new();
    let mut child = h.start().await;
    drop(h.target.take());
    let receipt = h.send("Nobody reads this").await;
    assert!(matches!(receipt.delivery, Delivery::Pending { .. }));
    let record = h.home.path().join(".claude/sessions/target.json");
    let saved = fs::read(&record).unwrap();
    fs::remove_file(&record).unwrap();
    // Discovery and the retry tick both run every 3 s.
    let (harness, id) = (&h, receipt.message_id);
    let reason = eventually("the message was not refused", || async move {
        if let Reply::Status { messages, .. } = harness.rpc(Request::Status).await
            && let Some(m) = messages.iter().find(|m| m.message_id == id)
            && let Delivery::Refused { reason } = &m.delivery
        {
            return Some(reason.clone());
        }
        None
    })
    .await;
    assert!(reason.contains("target has ended"), "{reason}");
    // The same session id returns: the refused message stays undelivered.
    fs::remove_file(&h.target_path).unwrap();
    h.target = Some(bind(&h.target_path));
    fs::write(&record, saved).unwrap();
    assert!(
        timeout(Duration::from_secs(7), h.target.as_ref().unwrap().accept())
            .await
            .is_err()
    );
    stop(&mut child).await;
}

/* REQ-038: A-1 AC-2..AC-5: a message for an ended session whose name a new
live session of the same project holds is refused naming the new session's
id; the new session receives nothing; a session with that name in another
project is not named; a send to the ended id gets the same reason, shown in
the receipt, the status and list_sessions' receipts. */
#[tokio::test]
async fn an_ended_session_names_its_live_successor() {
    let mut h = Harness::new();
    let mut child = h.start().await;
    drop(h.target.take());
    let receipt = h.send("For the old target").await;
    assert!(matches!(receipt.delivery, Delivery::Pending { .. }));
    let records = h.home.path().join(".claude/sessions");
    fs::remove_file(records.join("target.json")).unwrap();
    let inbox = h.home.path().join("inboxes");
    let record = |file: &str, id: Uuid, cwd: &str, socket: &Path| {
        fs::write(
            records.join(file),
            serde_json::to_vec(&json!({"pid":std::process::id(),"sessionId":id,"cwd":cwd,
                "messagingSocketPath":socket,"name":"target","status":"idle","kind":"interactive"}))
            .unwrap(),
        )
        .unwrap();
    };
    let successor = Uuid::new_v4();
    let successor_inbox = bind(&inbox.join("successor.sock"));
    record(
        "successor.json",
        successor,
        "/work/mono",
        &inbox.join("successor.sock"),
    );
    let _elsewhere = bind(&inbox.join("elsewhere.sock"));
    record(
        "elsewhere.json",
        Uuid::new_v4(),
        "/work/other",
        &inbox.join("elsewhere.sock"),
    );
    let expected = format!(
        "target has ended; not delivered. A live session has that name now: claude:{successor}."
    );
    let (harness, id) = (&h, receipt.message_id);
    let reason = eventually("the message was not refused", || async move {
        if let Reply::Status { messages, .. } = harness.rpc(Request::Status).await
            && let Some(m) = messages.iter().find(|m| m.message_id == id)
            && let Delivery::Refused { reason } = &m.delivery
        {
            return Some(reason.clone());
        }
        None
    })
    .await;
    assert_eq!(reason, expected);
    // A send to the ended id: the same reason in its receipt (AC-4).
    let again = h.send("Again for the old target").await;
    assert_eq!(
        again.delivery,
        Delivery::Refused {
            reason: expected.clone()
        }
    );
    match h
        .rpc(Request::List {
            sender: Some(h.sender_id.clone()),
            project: None,
        })
        .await
    {
        Reply::Sessions {
            recent_messages, ..
        } => {
            let listed = recent_messages
                .iter()
                .find(|r| r.message_id == again.message_id)
                .expect("receipt listed");
            assert_eq!(
                listed.delivery,
                Delivery::Refused {
                    reason: expected.clone()
                }
            );
        }
        other => panic!("Unexpected reply {other:?}"),
    }
    // Nothing is redirected to the successor.
    assert!(
        timeout(Duration::from_secs(4), successor_inbox.accept())
            .await
            .is_err()
    );
    stop(&mut child).await;
}

/* REQ-039: The first start of the installed bridge copies the config from the
old state folder into ~/.session-bridge and starts an empty history: the message
still pending there is not carried over or sent; the old folder is left as it
was. */
#[tokio::test]
async fn first_start_copies_config_and_leaves_old_messages_behind() {
    let h = Harness::new();
    let old = h.home.path().join(".local/state/session-bridge");
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    store::ensure_private_dir(&old).unwrap();
    store::ensure_private_dir(&old.join("messages")).unwrap();
    let user = json!({"provider": "user", "id": Uuid::new_v4()});
    store::write_json(&old.join("user.json"), &user).unwrap();
    let id = Uuid::new_v4();
    let pending = json!({
        "message_id": id,
        "sender": {"provider": "claude", "id": h.sender_id.trim_start_matches("claude:")},
        "recipient": {"provider": "claude", "id": h.target_id.trim_start_matches("claude:")},
        "message": "Left behind by the move",
        "delivery": {"state": "pending", "reason": "offline"},
        "created_at": 1,
    });
    let old_file = old.join("messages").join(format!("{id}.json"));
    store::write_json(&old_file, &pending).unwrap();
    let sessions = json!({
        h.sender_id.clone(): {"session_id": h.sender_id, "agent": "claude", "project": "mono",
            "cwd": "/work/mono", "name": "sender", "status": "idle", "kind": "interactive"},
    });
    store::write_json(&old.join("sessions.json"), &sessions).unwrap();
    let mut child = h.start().await;
    assert!(
        timeout(Duration::from_secs(5), h.target.as_ref().unwrap().accept())
            .await
            .is_err(),
        "an old message was sent"
    );
    let data = h.data();
    let kept: serde_json::Value =
        serde_json::from_slice(&fs::read(data.join("user.json")).unwrap()).unwrap();
    assert_eq!(kept, user);
    let history = fs::read_to_string(data.join(store::HISTORY)).unwrap_or_default();
    assert!(
        !history.contains(&id.to_string()),
        "an old message was carried"
    );
    assert!(old_file.is_file(), "the old folder was changed");
    assert!(!data.join("messages").exists());
    stop(&mut child).await;
}

/* REQ-039: A bridge on its own state folder (SESSION_BRIDGE_STATE) starts an
empty history beside the messages/ folder an older version left: the pending
message there is not carried or sent, and messages/ is left as it is. */
#[tokio::test]
async fn own_state_folder_leaves_old_messages_behind() {
    let h = Harness::new();
    let state = h.home.path().join("own-state");
    store::ensure_private_dir(&state).unwrap();
    store::ensure_private_dir(&state.join("messages")).unwrap();
    let id = Uuid::new_v4();
    let pending = json!({
        "message_id": id,
        "sender": {"provider": "claude", "id": h.sender_id.trim_start_matches("claude:")},
        "recipient": {"provider": "claude", "id": h.target_id.trim_start_matches("claude:")},
        "message": "Left in place",
        "delivery": {"state": "pending", "reason": "offline"},
        "created_at": 1,
    });
    let old_file = state.join("messages").join(format!("{id}.json"));
    store::write_json(&old_file, &pending).unwrap();
    let before = fs::read(&old_file).unwrap();
    let mut child = h.start_with(Some(&state)).await;
    assert!(
        timeout(Duration::from_secs(5), h.target.as_ref().unwrap().accept())
            .await
            .is_err(),
        "an old message was sent"
    );
    let history = fs::read_to_string(state.join(store::HISTORY)).unwrap_or_default();
    assert!(
        !history.contains(&id.to_string()),
        "an old message was carried"
    );
    assert_eq!(
        fs::read(&old_file).unwrap(),
        before,
        "messages/ was changed"
    );
    assert!(!h.data().exists(), "the home data folder was used");
    stop(&mut child).await;
}

/* REQ-039: A history line that is not a message (other than a torn last line)
stops the start with its line number, so no message falls back to an older
state and is resent. */
#[tokio::test]
async fn unreadable_history_line_fails_the_start() {
    let h = Harness::new();
    let data = h.data();
    store::ensure_private_dir(&data).unwrap();
    let message = |state: serde_json::Value| {
        json!({
            "message_id": Uuid::nil(),
            "sender": {"provider": "claude", "id": h.sender_id.trim_start_matches("claude:")},
            "recipient": {"provider": "claude", "id": h.target_id.trim_start_matches("claude:")},
            "message": "Sent once",
            "delivery": state,
            "created_at": 1,
        })
    };
    let history = format!(
        "{}\n{{\"broken\": true}}\n{}\n",
        message(json!({"state": "pending", "reason": "offline"})),
        message(json!({"state": "delivered"})),
    );
    let file = data.join(store::HISTORY);
    fs::write(&file, &history).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    let output = timeout(limit(), h.command(None).stderr(Stdio::piped()).output())
        .await
        .expect("the daemon did not stop")
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("history.jsonl line 2"), "{stderr}");
    assert_eq!(fs::read_to_string(&file).unwrap(), history);
}

/* REQ-006: Malformed send requests produce errors without creating durable work. */
#[tokio::test]
async fn invalid_message_does_not_enter_outbox() {
    let h = Harness::new();
    let mut child = h.start().await;
    let response = h
        .rpc(Request::Send {
            sender: h.sender_id.clone(),
            session_id: h.target_id.clone(),
            message: "\0".into(),
            project: None,
        })
        .await;
    assert!(matches!(response, Reply::Error { .. }));
    assert!(
        Store::open(h.data())
            .unwrap()
            .messages()
            .unwrap()
            .is_empty()
    );
    stop(&mut child).await;
}

/* REQ-005, REQ-014: MCP reconnects and scopes peers using its thread metadata, not its process directory. */
#[tokio::test]
async fn mcp_autoconnects_and_reconnects_to_the_queue() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let h = Harness::new();
    let raw = json!({"type":"session_meta","payload":{"id":"01a1d465-0b2b-76e2-ac61-2c442c669b71","cwd":"/work/mono","source":"cli"}});
    let caller =
        session_bridge::discovery::parse_codex_record(&raw.to_string(), std::process::id())
            .unwrap();
    let state = Store::open(h.data()).unwrap();
    store::write_json(
        &state.root.join("sessions.json"),
        &std::collections::BTreeMap::from([(caller.session_id.clone(), caller)]),
    )
    .unwrap();
    let target_path = h.home.path().join(".claude/sessions/target.json");
    let mut target: serde_json::Value =
        serde_json::from_slice(&fs::read(&target_path).unwrap()).unwrap();
    target["cwd"] = json!("/elsewhere/mono");
    fs::write(target_path, serde_json::to_vec(&target).unwrap()).unwrap();
    let mut daemon = h.start().await;
    let mut mcp = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("mcp")
        .env("HOME", h.home.path())
        .env("CODEX_HOME", h.home.path().join(".codex"))
        .env("CLAUDE_CONFIG_DIR", h.home.path().join(".claude"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"bridge-test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    ];
    for request in requests {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }
    let mut tools = Vec::new();
    loop {
        let line = timeout(limit(), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: serde_json::Value = serde_json::from_str(&line).unwrap();
        if response["id"] == 2 {
            for tool in response["result"]["tools"].as_array().unwrap() {
                tools.push(tool["name"].as_str().unwrap().to_owned());
            }
            break;
        }
    }
    // Listing and sending, the root role's tools (REQ-028), the issue
    // tools (REQ-043), the requirement tools (REQ-044) and reading the
    // channel (REQ-020 A-1 D-11).
    tools.sort();
    assert_eq!(
        tools,
        [
            "close_session",
            "create_issue",
            "create_requirement",
            "list_issues",
            "list_requirements",
            "list_sessions",
            "move_issue",
            "read_channel",
            "send_message",
            "show_issue",
            "show_requirement",
            "spawn_session",
            "trace_requirements",
            "update_issue",
            "update_requirement"
        ]
    );
    for id in [3, 4] {
        if id == 4 {
            stop(&mut daemon).await;
            daemon = h.start().await;
        }
        let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"list_sessions","arguments":{},"_meta":{"threadId":"01a1d465-0b2b-76e2-ac61-2c442c669b71"}}});
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        loop {
            let line = timeout(limit(), output.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let response: serde_json::Value = serde_json::from_str(&line).unwrap();
            if response["id"] == id {
                assert!(response.get("error").is_none(), "{response}");
                let content = response["result"]["content"][0]["text"].as_str().unwrap();
                let result: serde_json::Value = serde_json::from_str(content).unwrap();
                assert_eq!(result["sessions"].as_array().unwrap().len(), 1);
                assert_eq!(result["sessions"][0]["session_id"], h.sender_id);
                break;
            }
        }
    }
    drop(input);
    timeout(limit(), mcp.wait()).await.unwrap().unwrap();
    stop(&mut daemon).await;
}

/* REQ-005: Claude can publish or change its session identity after MCP initialization. */
#[tokio::test]
async fn claude_identity_can_be_registered_after_mcp_startup() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let h = Harness::new();
    let mut daemon = h.start().await;
    let sessions = h.home.path().join(".claude/sessions");
    let parked = h.home.path().join(".claude/parked");
    fs::rename(&sessions, &parked).unwrap();
    let mut mcp = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("mcp")
        .env("HOME", h.home.path())
        .env("CODEX_HOME", h.home.path().join(".codex"))
        .env("CLAUDE_CONFIG_DIR", h.home.path().join(".claude"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    let initialize = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"claude-startup-test","version":"1"}}});
    input
        .write_all(format!("{initialize}\n").as_bytes())
        .await
        .unwrap();
    timeout(limit(), output.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    fs::rename(&parked, &sessions).unwrap();
    let notification = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    let call = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_sessions","arguments":{}}});
    input
        .write_all(format!("{notification}\n{call}\n").as_bytes())
        .await
        .unwrap();
    loop {
        let line = timeout(limit(), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: serde_json::Value = serde_json::from_str(&line).unwrap();
        if response["id"] == 2 {
            assert!(response.get("error").is_none(), "{response}");
            break;
        }
    }
    drop(input);
    timeout(limit(), mcp.wait()).await.unwrap().unwrap();
    stop(&mut daemon).await;
}

/* REQ-042: A Claude session whose record says it is waiting shows what it
waits for in the session list, and a send to it answers with that label
while the message is delivered as before; once the record is no longer
waiting, the label is gone and a send carries none. */
#[tokio::test]
async fn a_waiting_claude_session_tells_the_sender() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let h = Harness::new();
    let mut child = h.start().await;
    // The target runs in a process of its own, so an MCP server started by
    // this test speaks for the sender alone.
    let mut target_process = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let target_pid = target_process.id().unwrap();
    let record = |status: &str, extra: serde_json::Value| {
        let mut value = json!({"pid":target_pid,"sessionId":h.target_id.strip_prefix("claude:").unwrap(),"cwd":"/work/mono","messagingSocketPath":h.target_path,"name":"target","status":status,"kind":"interactive"});
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let records = h.home.path().join(".claude/sessions");
        fs::write(
            records.join("target.tmp"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
        fs::rename(records.join("target.tmp"), records.join("target.json")).unwrap();
    };
    let waiting_for = || async {
        match h
            .rpc(Request::List {
                sender: Some(h.sender_id.clone()),
                project: None,
            })
            .await
        {
            Reply::Sessions { sessions, .. } => {
                sessions
                    .into_iter()
                    .find(|s| s.session_id == h.target_id)
                    .expect("target is listed")
                    .waiting_for
            }
            other => panic!("Unexpected reply {other:?}"),
        }
    };
    let until = async |want: Option<&str>| {
        eventually(
            &format!("waiting_for never became {want:?}"),
            || async move { (waiting_for().await.as_deref() == want).then_some(()) },
        )
        .await
    };

    record(
        "waiting",
        json!({"waitingFor": " permission\n", "updatedAt": 1}),
    );
    until(Some("permission")).await;
    let receipt = h.send("Check the release notes").await;
    assert_eq!(receipt.recipient_waiting.as_deref(), Some("permission"));
    assert_eq!(receipt.delivery, Delivery::Queued);
    let sent = receive(h.target.as_ref().unwrap()).await;
    assert!(
        format!("{:?}", sent.message).contains("Check the release notes"),
        "{sent:?}"
    );
    // Not saved with the message: the listing's receipts carry no label.
    let listed = h
        .rpc(Request::List {
            sender: Some(h.sender_id.clone()),
            project: None,
        })
        .await;
    let Reply::Sessions {
        recent_messages, ..
    } = listed
    else {
        panic!("Unexpected reply {listed:?}");
    };
    assert!(!recent_messages.is_empty());
    assert!(
        recent_messages
            .iter()
            .all(|r| r.recipient_waiting.is_none())
    );

    // Through MCP, the sender reads the line by the recipient's name.
    let mut mcp = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("mcp")
        .env("HOME", h.home.path())
        .env("CODEX_HOME", h.home.path().join(".codex"))
        .env("CLAUDE_CONFIG_DIR", h.home.path().join(".claude"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"waiting-test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"send_message","arguments":{"session_id":h.target_id,"message":"Through MCP"}}}),
    ];
    for request in requests {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }
    let content = loop {
        let line = timeout(limit(), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: serde_json::Value = serde_json::from_str(&line).unwrap();
        if response["id"] == 2 {
            assert!(response.get("error").is_none(), "{response}");
            break response["result"]["content"].clone();
        }
    };
    let result: serde_json::Value =
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        result["receipt"]["recipient_waiting"], "permission",
        "{content}"
    );
    assert_eq!(
        result["receipt"]["sender"]["id"]
            .as_str()
            .map(|id| format!("claude:{id}")),
        Some(h.sender_id.clone()),
        "{content}"
    );
    assert_eq!(
        content[1]["text"],
        "target is waiting for its user (permission); your message is queued and is read after the user answers. Do not resend.",
        "{content}"
    );
    drop(input);
    timeout(limit(), mcp.wait()).await.unwrap().unwrap();

    // A stray waitingFor on a session that is not waiting means nothing.
    record("busy", json!({"waitingFor": "permission"}));
    until(None).await;
    let receipt = h.send("Second note").await;
    assert_eq!(receipt.recipient_waiting, None);
    assert_eq!(receipt.delivery, Delivery::Queued);
    stop(&mut child).await;
    target_process.kill().await.unwrap();
}

/* REQ-053: AC-2, AC-6: Claude sessions whose records carry a tail after
their JSON (an extra brace, bytes that are not UTF-8) are discovered: the
sender is identified as the caller of its MCP send_message, the message is
delivered to the target as to any live Claude session, and discovery leaves
the bytes of every record unchanged. */
#[tokio::test]
async fn sessions_with_a_tail_after_their_record_are_identified() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let h = Harness::new();
    // The target runs in a process of its own, so the MCP server started by
    // this test speaks for the sender alone.
    let mut target_process = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let target_pid = target_process.id().unwrap();
    let records = h.home.path().join(".claude/sessions");
    let target = json!({"pid":target_pid,"sessionId":h.target_id.strip_prefix("claude:").unwrap(),"cwd":"/work/mono","messagingSocketPath":h.target_path,"name":"target","status":"idle","kind":"interactive"});
    let mut target_bytes = serde_json::to_vec(&target).unwrap();
    target_bytes.extend_from_slice(b"}\xff\xfe stale");
    fs::write(records.join("target.json"), &target_bytes).unwrap();
    let mut sender_bytes = fs::read(records.join("sender.json")).unwrap();
    sender_bytes.extend_from_slice(b", \"kind\": \"old\"}}");
    fs::write(records.join("sender.json"), &sender_bytes).unwrap();
    let mut daemon = h.start().await;

    let mut mcp = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("mcp")
        .env("HOME", h.home.path())
        .env("CODEX_HOME", h.home.path().join(".codex"))
        .env("CLAUDE_CONFIG_DIR", h.home.path().join(".claude"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"tail-test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"send_message","arguments":{"session_id":h.target_id,"message":"Despite the tail"}}}),
    ];
    for request in requests {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }
    let content = loop {
        let line = timeout(limit(), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: serde_json::Value = serde_json::from_str(&line).unwrap();
        if response["id"] == 2 {
            assert!(response.get("error").is_none(), "{response}");
            assert_ne!(response["result"]["isError"], true, "{response}");
            break response["result"]["content"].clone();
        }
    };
    let result: serde_json::Value =
        serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        result["receipt"]["sender"]["id"]
            .as_str()
            .map(|id| format!("claude:{id}")),
        Some(h.sender_id.clone()),
        "{content}"
    );
    assert_eq!(
        result["receipt"]["delivery"]["state"], "queued",
        "{content}"
    );
    let sent = receive(h.target.as_ref().unwrap()).await;
    assert!(
        format!("{:?}", sent.message).contains("Despite the tail"),
        "{sent:?}"
    );
    drop(input);
    timeout(limit(), mcp.wait()).await.unwrap().unwrap();
    stop(&mut daemon).await;
    assert_eq!(fs::read(records.join("target.json")).unwrap(), target_bytes);
    assert_eq!(fs::read(records.join("sender.json")).unwrap(), sender_bytes);
    target_process.kill().await.unwrap();
}
