//! Cross-platform checks of the control endpoint: Unix socket or named pipe.
use session_bridge::{
    daemon::Config,
    discovery::Sources,
    protocol::{Reply, Request},
    transport,
};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    process::{Child, Command},
    time::sleep,
};

fn config(home: &Path) -> Config {
    Config {
        supervised: true,
        tray: false,
        releases: String::new(),
        crontab: String::new(),
        ssh: String::new(),
        terminal: None,
        state: home.join(".local/state/session-bridge"),
        data: home.join(".session-bridge"),
        home: home.to_path_buf(),
        sources: Sources {
            codex_home: home.join(".codex"),
            claude_home: home.join(".claude"),
            antigravity_home: home.join(".gemini/antigravity"),
            gemini_config: home.join(".gemini/config"),
        },
        codex: "codex".into(),
        notify: false,
    }
}
fn daemon(home: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("daemon")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}
async fn rpc(config: &Config, request: &Request) -> anyhow::Result<Reply> {
    let mut stream = transport::connect(&config.socket()).await?;
    transport::write_frame(&mut stream, request).await?;
    transport::read_frame(&mut stream).await
}
async fn wait_ready(config: &Config, child: &mut Child) -> u32 {
    for _ in 0..200 {
        if let Ok(Reply::Health { pid }) = rpc(config, &Request::Health).await {
            return pid;
        }
        if let Some(status) = child.try_wait().unwrap() {
            panic!("Daemon exited: {status}");
        }
        sleep(Duration::from_millis(50)).await;
    }
    panic!("Daemon did not start")
}

/* REQ-016: The service answers on its private control endpoint, serves
consecutive and concurrent clients, and reports an empty durable store. */
#[tokio::test]
async fn control_endpoint_serves_status_and_listing() {
    let home = tempfile::tempdir().unwrap();
    let config = config(home.path());
    let mut child = daemon(home.path());
    let pid = wait_ready(&config, &mut child).await;
    assert_eq!(Some(pid), child.id());
    let (first, second, third) = tokio::join!(
        rpc(&config, &Request::Status),
        rpc(&config, &Request::Status),
        rpc(&config, &Request::Health)
    );
    for reply in [first.unwrap(), second.unwrap()] {
        match reply {
            Reply::Status {
                pid: owner,
                messages,
                ..
            } => {
                assert_eq!(owner, pid);
                assert!(messages.is_empty());
            }
            other => panic!("Unexpected reply {other:?}"),
        }
    }
    assert!(matches!(third.unwrap(), Reply::Health { .. }));
    let project = home.path().to_str().unwrap().to_owned();
    let reply = rpc(
        &config,
        &Request::List {
            sender: None,
            project: Some(project),
        },
    )
    .await
    .unwrap();
    assert!(matches!(reply, Reply::Sessions { sessions, .. } if sessions.is_empty()));
    child.kill().await.unwrap();
}

/* REQ-016: A send from an unknown session is rejected and nothing is saved. */
#[tokio::test]
async fn rejects_send_from_unregistered_session() {
    let home = tempfile::tempdir().unwrap();
    let config = config(home.path());
    let mut child = daemon(home.path());
    wait_ready(&config, &mut child).await;
    let reply = rpc(
        &config,
        &Request::Send {
            sender: format!("codex:{}", uuid::Uuid::new_v4()),
            session_id: format!("claude:{}", uuid::Uuid::new_v4()),
            message: "hello".into(),
            project: None,
        },
    )
    .await
    .unwrap();
    assert!(matches!(reply, Reply::Error { .. }));
    match rpc(&config, &Request::Status).await.unwrap() {
        Reply::Status { messages, .. } => assert!(messages.is_empty()),
        other => panic!("Unexpected reply {other:?}"),
    }
    child.kill().await.unwrap();
}

/* REQ-015: A slow session discovery does not prevent an unrelated status
request from being served while an unknown caller is being resolved. */
#[cfg(unix)]
#[tokio::test]
async fn status_is_served_while_unknown_caller_discovery_is_blocked() {
    let home = tempfile::tempdir().unwrap();
    let config = config(home.path());
    let mut child = daemon(home.path());
    wait_ready(&config, &mut child).await;
    let sessions = home.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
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
    let request = Request::Send {
        sender: format!("codex:{}", uuid::Uuid::new_v4()),
        session_id: format!("claude:{}", uuid::Uuid::new_v4()),
        message: "hello".into(),
        project: None,
    };
    let unknown = async {
        use tokio::io::AsyncWriteExt;
        let mut stream = transport::connect(&config.socket()).await?;
        transport::write_frame(&mut stream, &request).await?;
        stream.shutdown().await?;
        transport::read_frame::<Reply>(&mut stream).await
    };
    tokio::pin!(unknown);
    tokio::select! {
        result = &mut unknown => panic!("discovery did not block: {result:?}"),
        opened = tokio::time::timeout(Duration::from_secs(8), opened_rx) => opened.unwrap().unwrap(),
    }
    std::fs::remove_file(sessions.join("blocked.json")).unwrap();
    let status = tokio::time::timeout(Duration::from_secs(1), rpc(&config, &Request::Status)).await;
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    assert!(
        matches!(status, Ok(Ok(Reply::Status { .. }))),
        "status stalled: {status:?}"
    );
    assert!(matches!(unknown.await.unwrap(), Reply::Error { .. }));
    child.kill().await.unwrap();
}

/* REQ-015: A discovery-dependent request expires before the transport
deadline, and a late discovery round cannot create a message for it. */
#[cfg(unix)]
#[tokio::test]
async fn discovery_timeout_replies_without_creating_a_message() {
    let home = tempfile::tempdir().unwrap();
    let config = config(home.path());
    let mut child = daemon(home.path());
    wait_ready(&config, &mut child).await;
    let sessions = home.path().join(".claude/sessions");
    std::fs::create_dir_all(&sessions).unwrap();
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
    let request = Request::Send {
        sender: format!("codex:{}", uuid::Uuid::new_v4()),
        session_id: format!("claude:{}", uuid::Uuid::new_v4()),
        message: "hello".into(),
        project: None,
    };
    let unknown = rpc(&config, &request);
    tokio::pin!(unknown);
    tokio::select! {
        result = &mut unknown => panic!("discovery did not block: {result:?}"),
        opened = tokio::time::timeout(Duration::from_secs(8), opened_rx) => opened.unwrap().unwrap(),
    }
    std::fs::remove_file(sessions.join("blocked.json")).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(9), &mut unknown).await;
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    assert!(matches!(result, Ok(Ok(Reply::Error { message })) if message.contains("timed out")));
    sleep(Duration::from_millis(100)).await;
    assert!(
        matches!(rpc(&config, &Request::Status).await.unwrap(), Reply::Status { messages, .. } if messages.is_empty())
    );
    child.kill().await.unwrap();
}

/* REQ-016: Only one service owns a state directory; a second one exits and
the first keeps answering. A restarted service serves the same endpoint. */
#[tokio::test]
async fn single_owner_and_restart() {
    let home = tempfile::tempdir().unwrap();
    let config = config(home.path());
    let mut first = daemon(home.path());
    let pid = wait_ready(&config, &mut first).await;
    let mut second = daemon(home.path());
    let status = tokio::time::timeout(Duration::from_secs(10), second.wait())
        .await
        .expect("second daemon must exit")
        .unwrap();
    assert!(!status.success());
    assert!(matches!(
        rpc(&config, &Request::Health).await.unwrap(),
        Reply::Health { pid: owner } if owner == pid
    ));
    first.kill().await.unwrap();
    first.wait().await.unwrap();
    let mut third = daemon(home.path());
    let restarted = wait_ready(&config, &mut third).await;
    assert_ne!(restarted, pid);
    third.kill().await.unwrap();
}

/* REQ-033: A client of an older version (a session's long-running MCP
server) still answers when the bridge replies with a result or fields it
does not know: the reply is forwarded as JSON; an error stays an error. */
#[cfg(unix)]
#[tokio::test]
async fn forwards_replies_it_does_not_know() {
    let home = tempfile::tempdir().unwrap();
    // A separate, unsupervised bridge: the client never touches the service.
    let config = Config {
        supervised: false,
        ..config(home.path())
    };
    session_bridge::store::ensure_private_dir(&config.state).unwrap();
    let listener = tokio::net::UnixListener::bind(config.socket()).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(config.socket(), std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let server = tokio::spawn(async move {
        let mut replies = vec![
            serde_json::json!({"result": "error", "message": "no"}),
            serde_json::json!({"result": "sessions", "sessions": [], "recent_messages": [
                {"delivery": {"state": "some_future_state"}, "sender": {"provider": "someone_new"}}]}),
        ];
        while !replies.is_empty() {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request: serde_json::Value = transport::read_frame(&mut stream).await.unwrap();
            let reply = if request["method"] == "health" {
                serde_json::json!({"result": "health", "pid": 1})
            } else {
                replies.pop().unwrap()
            };
            transport::write_frame(&mut stream, &reply).await.unwrap();
        }
    });
    let list = Request::List {
        sender: None,
        project: None,
    };
    let reply = session_bridge::client::call_value(&config, &list)
        .await
        .unwrap();
    assert_eq!(
        reply["recent_messages"][0]["delivery"]["state"],
        "some_future_state"
    );
    let error = session_bridge::client::call_value(&config, &list)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "no");
    server.await.unwrap();
}

/// A bridge run from a shell on a state folder of its own (unsupervised:
/// no client here ever starts the installed service), its startup held
/// `delay_ms` before the control socket is bound (debug builds, REQ-050).
fn slow_daemon(home: &Path, state: &Path, delay_ms: u64) -> Child {
    Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("daemon")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("SESSION_BRIDGE_STATE", state)
        .env("CODEX_HOME", home.join(".codex"))
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("SESSION_BRIDGE_TEST_START_DELAY_MS", delay_ms.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

/* REQ-050: AC-1, AC-2, AC-3, AC-6: while a bridge is still starting it
holds its lock (taken first, REQ-021) and has no control socket yet, so a
connect is refused at once instead of stalling; a second bridge on the same
state folder is refused, during startup and after; `session-bridge status`
started during the startup waits for it and succeeds, never reporting a
read timeout. */
#[tokio::test]
async fn a_slow_start_is_waited_for_not_stalled_on() {
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("bridge-state");
    let config = Config {
        supervised: false,
        state: state.clone(),
        data: state.clone(),
        ..config(home.path())
    };
    let lock = state.join("daemon.lock");
    let mut first = slow_daemon(home.path(), &state, 3000);
    let mut waited = 0;
    while !session_bridge::platform::lock_held(&lock) {
        assert!(first.try_wait().unwrap().is_none(), "the daemon exited");
        assert!(waited < 200, "the daemon took no lock");
        sleep(Duration::from_millis(50)).await;
        waited += 1;
    }
    // AC-6: the lock is held and the socket does not exist yet.
    #[cfg(unix)]
    assert!(
        !config.socket().exists(),
        "no socket before the loop accepts"
    );
    // AC-2: a connect fails at once.
    let started = std::time::Instant::now();
    assert!(transport::connect(&config.socket()).await.is_err());
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "{:?}",
        started.elapsed()
    );
    // AC-1: a status started now waits for the bridge.
    let status = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("status")
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("SESSION_BRIDGE_STATE", &state)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    // AC-3: a second bridge is refused while the first starts.
    let mut second = slow_daemon(home.path(), &state, 0);
    let refused = tokio::time::timeout(Duration::from_secs(10), second.wait())
        .await
        .expect("second daemon must exit")
        .unwrap();
    assert!(!refused.success());
    let out = tokio::time::timeout(Duration::from_secs(40), status.wait_with_output())
        .await
        .expect("status must finish")
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(!text.contains("Message read timeout"), "{text}");
    let pid = wait_ready(&config, &mut first).await;
    let mut third = slow_daemon(home.path(), &state, 0);
    let refused = tokio::time::timeout(Duration::from_secs(10), third.wait())
        .await
        .expect("third daemon must exit")
        .unwrap();
    assert!(!refused.success());
    assert!(matches!(
        rpc(&config, &Request::Health).await.unwrap(),
        Reply::Health { pid: owner } if owner == pid
    ));
    first.kill().await.unwrap();
}

/* REQ-050: a failed first discovery does not stop the start: the bridge
logs it, answers with the sessions it has, and the next discovery pass
fills in, as a failed pass in the loop does. Here Claude's sessions folder
is a file, so the first discovery fails; once it is a folder holding a live
session, the bridge lists it. */
#[cfg(unix)]
#[tokio::test]
async fn a_failed_first_discovery_is_retried_not_fatal() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("bridge-state");
    let config = Config {
        supervised: false,
        state: state.clone(),
        data: state.clone(),
        ..config(home.path())
    };
    let claude = home.path().join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(claude.join("sessions"), "not a folder").unwrap();
    let log = home.path().join("daemon.log");
    let mut child = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("daemon")
        .env("HOME", home.path())
        .env("SESSION_BRIDGE_STATE", &state)
        .env("CODEX_HOME", home.path().join(".codex"))
        .env("CLAUDE_CONFIG_DIR", &claude)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log).unwrap())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    wait_ready(&config, &mut child).await;
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(
        logged.contains("Session discovery failed at start; the next pass retries"),
        "{logged}"
    );

    let sockets = tempfile::Builder::new()
        .prefix("sb-ds-")
        .tempdir_in("/tmp")
        .unwrap();
    let inbox = sockets.path().join("in.sock");
    let _listener = tokio::net::UnixListener::bind(&inbox).unwrap();
    std::fs::set_permissions(&inbox, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::remove_file(claude.join("sessions")).unwrap();
    std::fs::create_dir(claude.join("sessions")).unwrap();
    let id = uuid::Uuid::new_v4();
    let record = serde_json::json!({"pid": std::process::id(), "sessionId": id,
        "cwd": home.path(), "messagingSocketPath": inbox, "name": "late-1",
        "status": "idle", "kind": "interactive"});
    std::fs::write(
        claude.join("sessions/late.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    let wanted = format!("claude:{id}");
    let list = Request::List {
        sender: None,
        project: None,
    };
    let mut found = false;
    for _ in 0..200 {
        if let Ok(Reply::Sessions { sessions, .. }) = rpc(&config, &list).await
            && sessions.iter().any(|s| s.session_id == wanted)
        {
            found = true;
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    assert!(found, "the next pass found the session");
    child.kill().await.unwrap();
}

/* REQ-050: a starting daemon retries its lock for up to 1 second, so a
client checking the lock at the same moment does not stop the start; a
daemon beside one that really runs is still refused, within about that
second (REQ-021). */
#[tokio::test]
async fn a_lock_check_during_start_does_not_stop_it() {
    use fs2::FileExt;
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("bridge-state");
    session_bridge::store::ensure_private_dir(&state).unwrap();
    let config = Config {
        supervised: false,
        state: state.clone(),
        data: state.clone(),
        ..config(home.path())
    };
    let lock = state.join("daemon.lock");
    std::fs::File::create(&lock).unwrap();
    // A client checking the lock over and over: held 20 ms, free 10 ms.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let checker = {
        let (stop, lock) = (stop.clone(), lock.clone());
        std::thread::spawn(move || {
            let file = std::fs::File::open(&lock).unwrap();
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                if file.try_lock_exclusive().is_ok() {
                    std::thread::sleep(Duration::from_millis(20));
                    FileExt::unlock(&file).unwrap();
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    };
    let mut first = slow_daemon(home.path(), &state, 0);
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while !matches!(
        rpc(&config, &Request::Health).await,
        Ok(Reply::Health { .. })
    ) {
        if let Some(status) = first.try_wait().unwrap() {
            panic!("the daemon gave up on a lock that was only checked: {status}");
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the daemon did not start"
        );
        sleep(Duration::from_millis(20)).await;
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    checker.join().unwrap();
    let pid = wait_ready(&config, &mut first).await;
    let started = std::time::Instant::now();
    let mut second = slow_daemon(home.path(), &state, 0);
    let refused = tokio::time::timeout(Duration::from_secs(10), second.wait())
        .await
        .expect("second daemon must exit")
        .unwrap();
    assert!(!refused.success());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(matches!(
        rpc(&config, &Request::Health).await.unwrap(),
        Reply::Health { pid: owner } if owner == pid
    ));
    first.kill().await.unwrap();
}

/// A record of a live Claude session under `claude`.
#[cfg(unix)]
fn claude_session(
    claude: &Path,
    file: &str,
    pid: u32,
    name: &str,
    cwd: &Path,
    socket: &Path,
) -> String {
    let id = uuid::Uuid::new_v4();
    let record = serde_json::json!({"pid": pid, "sessionId": id, "cwd": cwd,
        "messagingSocketPath": socket, "name": name, "status": "idle", "kind": "interactive"});
    std::fs::write(
        claude.join("sessions").join(file),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    format!("claude:{id}")
}
#[cfg(unix)]
async fn delivery_of(config: &Config, id: uuid::Uuid) -> Option<session_bridge::domain::Delivery> {
    match rpc(config, &Request::Status).await {
        Ok(Reply::Status { messages, .. }) => messages
            .into_iter()
            .find(|m| m.message_id == id)
            .map(|m| m.delivery),
        _ => None,
    }
}

/* REQ-050, REQ-038: until the first discovery succeeds, the bridge does not
know who ended, so a pending message is never refused as sent to an ended
session: after a start whose first discovery failed, a message saved for a
live session stays pending, and is delivered once a discovery finds it. */
#[cfg(unix)]
#[tokio::test]
async fn a_failed_first_discovery_refuses_no_pending_message() {
    use session_bridge::domain::Delivery;
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let state = home.path().join("bridge-state");
    let config = Config {
        supervised: false,
        state: state.clone(),
        data: state.clone(),
        ..config(home.path())
    };
    let claude = home.path().join(".claude");
    std::fs::create_dir_all(claude.join("sessions")).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-pm-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let bind = |name: &str| {
        let path = dir.join(name);
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        (listener, path)
    };
    // The recipient's inbox exists but accepts nothing yet, so a message to
    // it stays pending; the sender is a second live session.
    // A regular file, not a socket: discovery lists the session, since the path
    // exists (src/discovery/native.rs:420), and every connect is refused before
    // any connect(2) (src/platform/unix.rs:92, :64-71), so its messages stay
    // pending (src/transport.rs:127-133). A listener bound and dropped instead
    // can be inherited by a parallel test's child on macOS, which has no
    // SOCK_CLOEXEC, and then accepts (#89).
    let inbox = dir.join("in.sock");
    std::fs::write(&inbox, "").unwrap();
    let (_sender_inbox, sender_path) = bind("from.sock");
    let sleeper = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let recipient = claude_session(
        &claude,
        "to.json",
        std::process::id(),
        "to-1",
        home.path(),
        &inbox,
    );
    let sender = claude_session(
        &claude,
        "from.json",
        sleeper.id().unwrap(),
        "from-1",
        home.path(),
        &sender_path,
    );
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_session-bridge"))
            .arg("daemon")
            .env("HOME", home.path())
            .env("SESSION_BRIDGE_STATE", &state)
            .env("CODEX_HOME", home.path().join(".codex"))
            .env("CLAUDE_CONFIG_DIR", &claude)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    let mut first = start();
    wait_ready(&config, &mut first).await;
    let list = Request::List {
        sender: None,
        project: None,
    };
    for _ in 0..200 {
        if let Ok(Reply::Sessions { sessions, .. }) = rpc(&config, &list).await
            && sessions.iter().any(|s| s.session_id == recipient)
            && sessions.iter().any(|s| s.session_id == sender)
        {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    let sent = rpc(
        &config,
        &Request::Send {
            sender: sender.clone(),
            session_id: recipient.clone(),
            message: "kept while discovery fails".into(),
            project: None,
        },
    )
    .await
    .unwrap();
    let Reply::Receipt { receipt } = sent else {
        panic!("not a receipt: {sent:?}")
    };
    assert!(
        matches!(receipt.delivery, Delivery::Pending { .. }),
        "{receipt:?}"
    );
    first.kill().await.unwrap();
    first.wait().await.unwrap();

    // The next start's first discovery fails: the sessions folder is a file.
    std::fs::rename(claude.join("sessions"), claude.join("sessions.kept")).unwrap();
    std::fs::write(claude.join("sessions"), "not a folder").unwrap();
    let mut second = start();
    wait_ready(&config, &mut second).await;
    // Several pending retries run (every 3 s, the first at once).
    sleep(Duration::from_millis(4000)).await;
    let held = delivery_of(&config, receipt.message_id).await;
    assert!(matches!(held, Some(Delivery::Pending { .. })), "{held:?}");

    // Discovery works again and the inbox accepts: the message arrives.
    std::fs::remove_file(claude.join("sessions")).unwrap();
    std::fs::rename(claude.join("sessions.kept"), claude.join("sessions")).unwrap();
    std::fs::remove_file(&inbox).unwrap();
    let (open, _) = bind("in.sock");
    let read = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let (mut stream, _) = open.accept().await.unwrap();
        let mut text = String::new();
        let _ =
            tokio::time::timeout(Duration::from_secs(2), stream.read_to_string(&mut text)).await;
        text
    });
    let mut last = None;
    for _ in 0..300 {
        last = delivery_of(&config, receipt.message_id).await;
        if matches!(last, Some(Delivery::Queued)) {
            break;
        }
        assert!(!matches!(last, Some(Delivery::Refused { .. })), "{last:?}");
        sleep(Duration::from_millis(50)).await;
    }
    assert!(matches!(last, Some(Delivery::Queued)), "{last:?}");
    let text = tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .unwrap()
        .unwrap();
    assert!(text.contains("kept while discovery fails"), "{text}");
    second.kill().await.unwrap();
}
