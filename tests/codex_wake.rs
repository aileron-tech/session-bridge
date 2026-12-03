//! Codex delivery on this laptop with stand-ins (REQ-015, REQ-025): a stand-in
//! `codex`, a process holding a rollout open (a live thread), a stand-in app
//! server on the control socket, and a Codex queue database. Unix only.
#![cfg(unix)]
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use session_bridge::protocol::{Reply, Request};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{net::UnixListener, process::Child, sync::mpsc, time::timeout};
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node};

const CODEX: &str = r#"#!/bin/sh
# Stand-in for `codex queue --thread T --message M`: records and confirms.
n=$(wc -l < "$CODEX_HOME/queue-calls.txt" 2>/dev/null || echo 0)
echo "$@" >> "$CODEX_HOME/queue-calls.txt"
echo "Queued message q-$((n + 1)) for thread $3."
"#;
const CRONTAB: &str = "#!/bin/sh\nif [ \"$1\" = \"-l\" ]; then cat \"$CRONTAB_FILE\" 2>/dev/null; else cat > \"$CRONTAB_FILE\"; fi\n";

/// Holds its first argument open until killed, from a process whose ps
/// arguments name `codex-hold`, as a Codex process holds its rollout;
/// touches its second argument once the file is held. Its `sleep` children
/// do not inherit the file.
const HOLD: &str = "#!/bin/sh\nexec 3<\"$1\"\n: > \"$2\"\nwhile :; do sleep 1 3<&-; done\n";

/// A `codex-hold` process holding `file`, started from `dir`, once it holds
/// it (at most 5 s).
fn hold(dir: &Path, file: &Path) -> Child {
    let script = dir.join("codex-hold");
    if !script.exists() {
        fs::write(&script, HOLD).unwrap();
    }
    let ready = dir.join(format!("held-{}", Uuid::new_v4()));
    let holder = tokio::process::Command::new("/bin/sh")
        .arg(&script)
        .arg(file)
        .arg(&ready)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while !ready.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the codex-hold process did not hold {}",
            file.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    holder
}

/// How a stand-in app server answers one request: its `result`, or an
/// error message.
type Handler = fn(&Value) -> Result<Value, &'static str>;

/// A handler's error that makes the stand-in never answer.
const HANG: &str = "(no answer)";

/// Answers every request with an empty result.
fn agreeing(_: &Value) -> Result<Value, &'static str> {
    Ok(json!({}))
}

/// A stand-in Codex app server: answers each request with `handler` and
/// reports every message it gets.
fn app_server(socket: &Path, handler: Handler) -> mpsc::UnboundedReceiver<Value> {
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(socket).unwrap();
    let (seen, received) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut queued = 0;
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(&text).unwrap();
                let _ = seen.send(request.clone());
                if request.get("id").is_none() {
                    continue;
                }
                let answer = match handler(&request) {
                    Ok(result)
                        if request["method"] == "thread/queue/add" && result == json!({}) =>
                    {
                        queued += 1;
                        Ok(json!({"queuedSubmission": {
                            "id": format!("q-{queued}"),
                            "clientUserMessageId": request["params"]["clientUserMessageId"],
                            "input": request["params"]["input"]
                        }}))
                    }
                    other => other,
                };
                let reply = match answer {
                    // Stands for an answer that never comes.
                    Err(HANG) => continue,
                    Ok(result) => json!({"id": request["id"], "result": result}),
                    Err(why) => {
                        json!({"id": request["id"], "error": {"code": -32600, "message": why}})
                    }
                };
                ws.send(Message::text(reply.to_string())).await.unwrap();
            }
        }
    });
    received
}
fn methods(requests: &mut mpsc::UnboundedReceiver<Value>) -> Vec<Value> {
    let mut all = Vec::new();
    while let Ok(request) = requests.try_recv() {
        all.push(request);
    }
    all
}

/// A bridge with a stand-in `codex` and crontab, one live Codex thread in
/// #mono, and (with `inbox`) a Claude session of its own.
struct Setup {
    node: Node,
    codex_home: PathBuf,
    thread: Uuid,
    _holder: Child,
}
fn setup(inbox: Option<&Path>) -> Setup {
    let mut node = Node::new("a", inbox);
    let codex_home = node.home.path().join(".codex");
    let tools = node.home.path().join("tools");
    fs::create_dir_all(&tools).unwrap();
    for (name, text) in [("codex", CODEX), ("crontab", CRONTAB)] {
        fs::write(tools.join(name), text).unwrap();
        fs::set_permissions(tools.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
    fs::write(tools.join("crontab.txt"), "").unwrap();
    node.env.extend([
        (
            "SESSION_BRIDGE_CODEX_BIN".into(),
            tools.join("codex").display().to_string(),
        ),
        (
            "SESSION_BRIDGE_CRONTAB".into(),
            tools.join("crontab").display().to_string(),
        ),
        (
            "CRONTAB_FILE".into(),
            tools.join("crontab.txt").display().to_string(),
        ),
    ]);
    // A live Codex thread: a process holds its rollout open, as Codex does.
    let thread = Uuid::new_v4();
    let sessions = codex_home.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    let rollout = sessions.join(format!("rollout-{thread}.jsonl"));
    fs::write(
        &rollout,
        format!("{}\n", json!({"type": "session_meta", "payload": {"id": thread, "cwd": "/work/mono", "source": "cli"}})),
    )
    .unwrap();
    let holder = hold(&tools, &rollout);
    Setup {
        node,
        codex_home,
        thread,
        _holder: holder,
    }
}
async fn wait_for_session(page: &AdminPage, session: &str) {
    common::eventually("the Codex session", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session_id"] == session)
            .then_some(())
    })
    .await;
}
/// Codex's queue holding `messages` (bridge message ids) for `thread`.
fn codex_queue(codex_home: &Path, thread: &Uuid, messages: &[Uuid]) {
    let database = codex_home.join("queue_1.sqlite");
    let _ = fs::remove_file(&database);
    let mut sql = "create table queued_items(id text, thread_id text, payload_json text, queue_order integer, created_at_ms integer);".to_owned();
    for (i, id) in messages.iter().enumerate() {
        let payload = json!({"UserInput": {"content": [{"type": "text", "text": format!("From: user\nMessage ID: {id}\nContent: x")}]}});
        sql.push_str(&format!(
            "insert into queued_items values('q{i}','{thread}','{}',{i},{i});",
            payload.to_string().replace('\'', "''")
        ));
    }
    let made = std::process::Command::new("/usr/bin/sqlite3")
        .arg(&database)
        .arg(sql)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

/// Codex's queue holding (queued id, bridge message id) pairs for `thread`.
fn codex_queue_ids(codex_home: &Path, thread: &Uuid, items: &[(&str, Uuid)]) {
    let database = codex_home.join("queue_1.sqlite");
    let _ = fs::remove_file(&database);
    let mut sql = "create table queued_items(id text, thread_id text, payload_json text, queue_order integer, created_at_ms integer);".to_owned();
    for (i, (queued, id)) in items.iter().enumerate() {
        let payload = json!({"UserInput": {"content": [{"type": "text", "text": format!("From: user\nMessage ID: {id}\nContent: x")}]}});
        sql.push_str(&format!(
            "insert into queued_items values('{queued}','{thread}','{}',{i},{i});",
            payload.to_string().replace('\'', "''")
        ));
    }
    let made = std::process::Command::new("/usr/bin/sqlite3")
        .arg(&database)
        .arg(sql)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

/* REQ-015: A message from the user to a live Codex session is queued with
`codex queue` and Codex's app server is then asked to start exactly that
queued item (experimental API, after initialize). */
#[tokio::test]
async fn the_users_codex_messages_are_started() {
    let mut s = setup(None);
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        agreeing,
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;

    let sent = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "Kick off"}))
        .await;
    assert_eq!(sent["receipt"]["delivery"]["state"], "queued", "{sent}");
    let mut seen = Vec::new();
    loop {
        let next = timeout(Duration::from_secs(10), requests.recv())
            .await
            .unwrap()
            .unwrap();
        let started = next["method"] == "thread/queue/start";
        seen.push(next);
        if started {
            break;
        }
    }
    assert!(
        seen.iter().any(|r| r["method"] == "initialize"
            && r["params"]["capabilities"]["experimentalApi"] == true)
    );
    assert!(seen.iter().any(|r| r["method"] == "initialized"));
    let queued = seen
        .iter()
        .find(|r| r["method"] == "thread/queue/add")
        .unwrap();
    assert_eq!(queued["params"]["threadId"], s.thread.to_string());
    assert!(
        queued["params"]["input"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Kick off")
    );
    let start = seen
        .iter()
        .find(|r| r["method"] == "thread/queue/start")
        .unwrap();
    assert_eq!(start["params"]["threadId"], s.thread.to_string());
    assert_eq!(start["params"]["queuedSubmissionId"], "q-1");
    assert!(!s.codex_home.join("queue-calls.txt").exists());
    s.node.stop().await;
}

/* REQ-015: An agent's message to a Codex session is only queued: the bridge
never asks Codex to start it, so it cannot override the user's interrupt. */
#[tokio::test]
async fn agent_messages_are_not_started() {
    let sockets = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let inbox = dir.join("a.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&inbox).unwrap();
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o600)).unwrap();
    let mut s = setup(Some(&inbox));
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        agreeing,
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let reply = s
        .node
        .rpc(Request::Send {
            sender: s.node.session.clone(),
            session_id: session,
            message: "From a peer agent".into(),
            project: None,
        })
        .await;
    assert!(
        matches!(&reply, Reply::Receipt { receipt } if receipt.delivery == session_bridge::domain::Delivery::Queued),
        "{reply:?}"
    );
    let mut seen = Vec::new();
    while let Ok(Some(request)) = timeout(Duration::from_millis(300), requests.recv()).await {
        seen.push(request);
    }
    let additions: Vec<_> = seen
        .iter()
        .filter(|r| r["method"] == "thread/queue/add")
        .collect();
    assert_eq!(additions.len(), 1, "{seen:?}");
    assert!(
        additions[0]["params"]["input"][0]["text"]
            .as_str()
            .unwrap()
            .contains("From a peer agent")
    );
    assert!(!seen.iter().any(|r| r["method"] == "thread/queue/start"));
    assert!(!s.codex_home.join("queue-calls.txt").exists());
    s.node.stop().await;
}

/* REQ-025: A scheduled run skips a Codex session while the schedule's
previous post to it is still in Codex's queue, says so, and posts again once
Codex took it. */
#[tokio::test]
async fn schedules_skip_posts_still_in_codexs_queue() {
    let mut s = setup(None);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let saved = page
        .ok(json!({"method": "save_schedule", "cron": "@hourly", "project": "mono", "to": s.thread.to_string(), "message": "Status please"}))
        .await;
    let id = saved["schedules"][0]["id"].as_str().unwrap().to_owned();
    let run = async || -> Value {
        let out = s.node.cli(&["scheduled", &id]).await;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let first = run().await;
    let posted: Uuid = first["receipts"][0]["message_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    codex_queue(&s.codex_home, &s.thread, &[Uuid::new_v4(), posted]);
    let second = run().await;
    assert_eq!(second["receipts"], json!([]), "{second}");
    let skipped = second["skipped"][0].as_str().unwrap();
    assert!(
        skipped.ends_with("the previous post (just now) was not processed yet; sending skipped"),
        "{skipped}"
    );
    codex_queue(&s.codex_home, &s.thread, &[Uuid::new_v4()]);
    let third = run().await;
    assert_eq!(third["receipts"].as_array().unwrap().len(), 1, "{third}");
    s.node.stop().await;
}

/* REQ-015: When Codex refuses to start (an unloaded thread: no headless
run), the bridge reads the refusal; a missing app server is an error. */
#[tokio::test]
async fn a_refused_start_is_reported() {
    let dir = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("control.sock");
    let mut requests = app_server(&socket, |request| match request["method"].as_str() {
        Some("thread/queue/start") => Err("resume the thread before starting a queued message"),
        _ => Ok(json!({})),
    });
    let thread = Uuid::new_v4();
    let answer = session_bridge::codex_wake::start(&socket, &thread, Some("q1"))
        .await
        .unwrap();
    assert_eq!(
        answer,
        session_bridge::codex_wake::Answer::Refused(
            "resume the thread before starting a queued message".into()
        )
    );
    let seen: Vec<Value> = methods(&mut requests)
        .into_iter()
        .map(|r| r["method"].clone())
        .collect();
    assert_eq!(seen, ["initialize", "initialized", "thread/queue/start"]);
    let missing =
        session_bridge::codex_wake::start(&dir.path().join("none.sock"), &thread, None).await;
    assert!(missing.is_err());
}

/// A thread whose turn `t-run` is running; `turn/steer` answers per `steer`.
fn running_turn(
    request: &Value,
    steer: Result<Value, &'static str>,
) -> Result<Value, &'static str> {
    match request["method"].as_str() {
        Some("thread/turns/list") => {
            Ok(json!({"data": [{"id": "t-run", "status": "inProgress"}], "nextCursor": null}))
        }
        Some("turn/steer") => steer,
        Some("thread/queue/start") => Err("thread already has an active or pending turn"),
        _ => Ok(json!({})),
    }
}

/* REQ-015: Handing the user's post to a running turn names that turn, carries
the post's text, then removes the post from Codex's queue by its id. */
#[tokio::test]
async fn steers_into_the_running_turn_then_deletes() {
    let dir = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("control.sock");
    let mut requests = app_server(&socket, |r| running_turn(r, Ok(json!({"turnId": "t-run"}))));
    let thread = Uuid::new_v4();
    let done = session_bridge::codex_wake::steer(&socket, &thread, "q1", "Kick off")
        .await
        .unwrap();
    assert_eq!(
        done,
        session_bridge::codex_wake::Steer::Steered { deleted: Ok(()) }
    );
    let seen = methods(&mut requests);
    let names: Vec<&str> = seen.iter().map(|r| r["method"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "initialize",
            "initialized",
            "thread/turns/list",
            "turn/steer",
            "thread/queue/delete"
        ]
    );
    assert_eq!(seen[2]["params"]["threadId"], thread.to_string());
    assert_eq!(seen[3]["params"]["expectedTurnId"], "t-run");
    assert_eq!(seen[3]["params"]["input"][0]["text"], "Kick off");
    assert_eq!(seen[4]["params"]["queuedSubmissionId"], "q1");
}

/* REQ-015: A refused hand-over (for example a review turn) leaves the post in
Codex's queue: nothing is deleted. Without a running turn nothing is sent. */
#[tokio::test]
async fn a_refused_steer_leaves_the_post_queued() {
    let dir = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("control.sock");
    let mut requests = app_server(&socket, |r| {
        running_turn(r, Err("cannot steer a review turn"))
    });
    let thread = Uuid::new_v4();
    let done = session_bridge::codex_wake::steer(&socket, &thread, "q1", "Kick off")
        .await
        .unwrap();
    assert_eq!(
        done,
        session_bridge::codex_wake::Steer::Refused("cannot steer a review turn".into())
    );
    let names: Vec<String> = methods(&mut requests)
        .iter()
        .map(|r| r["method"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        !names.contains(&"thread/queue/delete".to_owned()),
        "{names:?}"
    );

    let idle_socket = dir.path().join("idle.sock");
    let mut idle = app_server(&idle_socket, |r| match r["method"].as_str() {
        Some("thread/turns/list") => Ok(json!({"data": [{"id": "t-old", "status": "completed"}]})),
        _ => Ok(json!({})),
    });
    let done = session_bridge::codex_wake::steer(&idle_socket, &thread, "q1", "Kick off")
        .await
        .unwrap();
    assert_eq!(done, session_bridge::codex_wake::Steer::NoActiveTurn);
    let names: Vec<String> = methods(&mut idle)
        .iter()
        .map(|r| r["method"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["initialize", "initialized", "thread/turns/list"]);
}

/// The rollout path the stand-in app server reported for each thread id.
static ROLLOUTS: std::sync::Mutex<std::collections::BTreeMap<String, PathBuf>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
/// Where the stand-in app server reported the rollout of `thread`.
fn stand_in_rollout(thread: &str) -> PathBuf {
    ROLLOUTS.lock().unwrap()[thread].clone()
}
/// Creates a thread with a new id, its rollout path in the thread's
/// directory; writes the rollout only when the thread is named, as Codex
/// 0.172.0 does.
fn creating(request: &Value) -> Result<Value, &'static str> {
    match request["method"].as_str() {
        Some("thread/start") => {
            let id = Uuid::new_v4().to_string();
            let cwd = Path::new(request["params"]["cwd"].as_str().unwrap());
            let path = cwd.join(format!("rollout-{id}.jsonl"));
            ROLLOUTS.lock().unwrap().insert(id.clone(), path.clone());
            Ok(json!({"thread": {"id": id, "path": path, "name": null}}))
        }
        Some("thread/name/set") => {
            let thread = request["params"]["threadId"].as_str().unwrap();
            fs::write(stand_in_rollout(thread), "{\"type\":\"session_meta\"}\n").unwrap();
            Ok(json!({}))
        }
        _ => Ok(json!({})),
    }
}
/// As [`creating`], but naming the thread writes no rollout.
fn creating_without_rollout(request: &Value) -> Result<Value, &'static str> {
    match request["method"].as_str() {
        Some("thread/name/set") => Ok(json!({})),
        _ => creating(request),
    }
}

/* REQ-028: The bridge creates a thread (directory, model and effort, never
approvals or sandbox, REQ-034) and names it over one connection, and gets its
id only once the rollout exists; a thread named without a rollout is an
error, not an id. */
#[tokio::test]
async fn creates_and_names_a_thread_only_with_its_rollout() {
    use session_bridge::codex_wake::{ThreadFailure, create_thread};
    let dir = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("control.sock");
    let mut requests = app_server(&socket, creating);
    let cwd = dir.path().to_str().unwrap();
    let id = create_thread(&socket, cwd, Some("gpt-x"), Some("high"), "mono-dev-1")
        .await
        .unwrap();
    let rollout = stand_in_rollout(&id.to_string());
    assert_eq!(rollout, dir.path().join(format!("rollout-{id}.jsonl")));
    assert!(rollout.exists());
    let seen = methods(&mut requests);
    let names: Vec<&str> = seen.iter().map(|r| r["method"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "initialize",
            "initialized",
            "thread/start",
            "thread/name/set"
        ]
    );
    assert_eq!(
        seen[2]["params"],
        json!({"cwd": cwd, "model": "gpt-x", "config": {"model_reasoning_effort": "high"}})
    );
    assert_eq!(
        seen[3]["params"],
        json!({"threadId": id.to_string(), "name": "mono-dev-1"})
    );

    let bare = dir.path().join("bare.sock");
    let mut bare_requests = app_server(&bare, creating_without_rollout);
    let failed = create_thread(&bare, cwd, None, None, "mono-dev-2").await;
    let seen = methods(&mut bare_requests);
    let names: Vec<&str> = seen.iter().map(|r| r["method"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "initialize",
            "initialized",
            "thread/start",
            "thread/name/set"
        ]
    );
    assert_eq!(seen[2]["params"], json!({"cwd": cwd}));
    let named = seen[3]["params"]["threadId"].as_str().unwrap();
    assert!(!stand_in_rollout(named).exists());
    assert_eq!(
        failed,
        Err(ThreadFailure::NoRollout(stand_in_rollout(named)))
    );
}

/* REQ-028: A refused thread/start, a missing app server and one that never
answers (within the 5 s limit) each fail the creation with their reason;
nothing is named. */
#[tokio::test]
async fn a_failed_thread_creation_names_nothing() {
    use session_bridge::codex_wake::{ThreadFailure, create_thread};
    let dir = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let refusing = dir.path().join("refusing.sock");
    let mut refused_requests = app_server(&refusing, |r| match r["method"].as_str() {
        Some("thread/start") => Err("not logged in"),
        _ => Ok(json!({})),
    });
    assert_eq!(
        create_thread(&refusing, "/w", None, None, "n").await,
        Err(ThreadFailure::Refused {
            step: "thread/start",
            why: "not logged in".into()
        })
    );
    assert!(
        !methods(&mut refused_requests)
            .iter()
            .any(|r| r["method"] == "thread/name/set")
    );
    let missing = create_thread(&dir.path().join("none.sock"), "/w", None, None, "n").await;
    assert!(
        matches!(missing, Err(ThreadFailure::Unreachable(_))),
        "{missing:?}"
    );
    let hanging = dir.path().join("hanging.sock");
    let mut hung_requests = app_server(&hanging, |r| match r["method"].as_str() {
        Some("thread/start") => Err(HANG),
        _ => Ok(json!({})),
    });
    let asked = std::time::Instant::now();
    assert_eq!(
        create_thread(&hanging, "/w", None, None, "n").await,
        Err(ThreadFailure::TimedOut)
    );
    assert!(asked.elapsed() < Duration::from_secs(7));
    assert!(
        !methods(&mut hung_requests)
            .iter()
            .any(|r| r["method"] == "thread/name/set")
    );
}

/* REQ-028: Stopping a thread's running turn names the turn
`thread/turns/list` reported; with no running turn nothing is interrupted. */
#[tokio::test]
async fn interrupts_the_running_turn() {
    use session_bridge::codex_wake::{Interrupt, interrupt};
    let dir = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("control.sock");
    let mut requests = app_server(&socket, |r| running_turn(r, Ok(json!({}))));
    let thread = Uuid::new_v4();
    assert_eq!(
        interrupt(&socket, &thread).await.unwrap(),
        Interrupt::Interrupted("t-run".into())
    );
    let seen = methods(&mut requests);
    let names: Vec<&str> = seen.iter().map(|r| r["method"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "initialize",
            "initialized",
            "thread/turns/list",
            "turn/interrupt"
        ]
    );
    assert_eq!(
        seen[3]["params"],
        json!({"threadId": thread.to_string(), "turnId": "t-run"})
    );

    let idle_socket = dir.path().join("idle.sock");
    let mut idle = app_server(&idle_socket, |r| match r["method"].as_str() {
        Some("thread/turns/list") => Ok(json!({"data": [{"id": "t-old", "status": "completed"}]})),
        _ => Ok(json!({})),
    });
    assert_eq!(
        interrupt(&idle_socket, &thread).await.unwrap(),
        Interrupt::NoActiveTurn
    );
    assert!(
        !methods(&mut idle)
            .iter()
            .any(|r| r["method"] == "turn/interrupt")
    );
    let refusing = dir.path().join("refusing.sock");
    let _refused = app_server(&refusing, |r| match r["method"].as_str() {
        Some("turn/interrupt") => Err("turn already ended"),
        _ => running_turn(r, Ok(json!({}))),
    });
    assert_eq!(
        interrupt(&refusing, &thread).await.unwrap(),
        Interrupt::Refused("turn already ended".into())
    );
}

/* REQ-015: The 30 s sweep asks Codex to start the user's post by its queued
id and never an agent's post; while a turn runs, a post younger than two
minutes is not handed to that turn. */
#[tokio::test]
async fn the_sweep_starts_user_posts_and_waits_two_minutes_to_steer() {
    let sockets = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let inbox = dir.join("a.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&inbox).unwrap();
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o600)).unwrap();
    let mut s = setup(Some(&inbox));
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        |r| running_turn(r, Ok(json!({"turnId": "t-run"}))),
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let user = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "Kick off"}))
        .await;
    let user_post: Uuid = user["receipt"]["message_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let agent = s
        .node
        .rpc(Request::Send {
            sender: s.node.session.clone(),
            session_id: session.clone(),
            message: "From a peer agent".into(),
            project: None,
        })
        .await;
    let Reply::Receipt { receipt } = agent else {
        panic!("{agent:?}")
    };
    // Codex's queue holds the agent's post first, then the user's.
    codex_queue_ids(
        &s.codex_home,
        &s.thread,
        &[("q-agent", receipt.message_id), ("q-user", user_post)],
    );
    // The sweep runs 30 s after the bridge started.
    tokio::time::sleep(Duration::from_secs(36)).await;
    let seen = methods(&mut requests);
    let starts: Vec<&Value> = seen
        .iter()
        .filter(|r| r["method"] == "thread/queue/start")
        .collect();
    assert!(!starts.is_empty(), "the sweep must ask: {seen:?}");
    for start in &starts {
        assert_ne!(start["params"]["queuedSubmissionId"], "q-agent", "{seen:?}");
    }
    assert!(
        starts
            .iter()
            .any(|r| r["params"]["queuedSubmissionId"] == "q-user"),
        "{seen:?}"
    );
    assert!(
        !seen.iter().any(|r| r["method"] == "turn/steer"),
        "nothing is handed over before two minutes: {seen:?}"
    );
    s.node.stop().await;
}

/* REQ-015: Older copies of a scheduled post still queued behind a newer copy
are removed from Codex's queue before anything is started: the sweep deletes
them by their queued ids, starts only the newest, and never removes a post
the user typed. */
#[tokio::test]
async fn the_sweep_removes_older_copies_of_a_scheduled_post() {
    let mut s = setup(None);
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        agreeing,
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let saved = page
        .ok(json!({"method": "save_schedule", "cron": "@hourly", "project": "mono", "to": s.thread.to_string(), "message": "Kick off"}))
        .await;
    let id = saved["schedules"][0]["id"].as_str().unwrap().to_owned();
    // Three runs while Codex's queue is still unread by the bridge: the
    // copies a bridge before 0.4.0 left behind.
    let mut copies = Vec::new();
    for _ in 0..3 {
        let out = s.node.cli(&["scheduled", &id]).await;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let run: Value = serde_json::from_slice(&out.stdout).unwrap();
        copies.push(
            run["receipts"][0]["message_id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        );
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
    let typed = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "Kick off"}))
        .await;
    let typed: Uuid = typed["receipt"]["message_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let adds: Vec<_> = methods(&mut requests)
        .into_iter()
        .filter(|r| r["method"] == "thread/queue/add")
        .collect();
    assert_eq!(adds.len(), 4);
    for (request, message) in adds.iter().zip([copies[0], copies[1], copies[2], typed]) {
        assert!(
            request["params"]["input"][0]["text"]
                .as_str()
                .unwrap()
                .contains(&message.to_string())
        );
    }
    // The stand-in acknowledges these four adds as q-1 through q-4.
    codex_queue_ids(
        &s.codex_home,
        &s.thread,
        &[
            ("q-1", copies[0]),
            ("q-4", typed),
            ("q-2", copies[1]),
            ("q-3", copies[2]),
        ],
    );
    tokio::time::sleep(Duration::from_secs(36)).await;
    // Judge only requests about the items this test put in the queue.
    let ours = ["q-1", "q-4", "q-2", "q-3"];
    let seen: Vec<Value> = methods(&mut requests)
        .into_iter()
        .filter(|r| {
            r["params"]["queuedSubmissionId"]
                .as_str()
                .is_some_and(|id| ours.contains(&id))
        })
        .collect();
    let deleted: Vec<&str> = seen
        .iter()
        .filter(|r| r["method"] == "thread/queue/delete")
        .map(|r| r["params"]["queuedSubmissionId"].as_str().unwrap())
        .collect();
    assert_eq!(deleted, ["q-1", "q-2"], "{seen:?}");
    let started: Vec<&str> = seen
        .iter()
        .filter(|r| r["method"] == "thread/queue/start")
        .map(|r| r["params"]["queuedSubmissionId"].as_str().unwrap())
        .collect();
    assert!(
        !started.iter().any(|id| ["q-1", "q-2"].contains(id)),
        "{seen:?}"
    );
    assert!(
        started.contains(&"q-4"),
        "the oldest of the user's remaining posts starts first: {seen:?}"
    );
    let first_delete = seen
        .iter()
        .position(|r| r["method"] == "thread/queue/delete")
        .unwrap();
    let first_start = seen
        .iter()
        .position(|r| r["method"] == "thread/queue/start")
        .unwrap();
    assert!(
        first_delete < first_start,
        "removal comes before any start: {seen:?}"
    );
    s.node.stop().await;
}

/// A user post queued 10 minutes ago, as the bridge stores it, waiting in
/// Codex's queue as `queued`.
fn aged_user_post(node: &Node, thread: &Uuid, queued: &str) {
    let id = Uuid::new_v4();
    // Written into the history the bridge reads (REQ-039).
    let data = node.data();
    session_bridge::store::ensure_private_dir(&data).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let envelope = json!({
        "message_id": id,
        "sender": {"provider": "user", "id": Uuid::new_v4()},
        "recipient": {"provider": "codex", "id": thread},
        "message": "Kick off",
        "project": "mono",
        "delivery": {"state": "queued"},
        "created_at": now - 600,
    });
    let mut history = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data.join(session_bridge::store::HISTORY))
        .unwrap();
    std::io::Write::write_all(&mut history, format!("{envelope}\n").as_bytes()).unwrap();
    let codex_home = node.home.path().join(".codex");
    codex_queue_ids(&codex_home, thread, &[(queued, id)]);
}
fn count(seen: &[Value], method: &str) -> usize {
    seen.iter().filter(|r| r["method"] == method).count()
}

/* REQ-015: A post waiting two minutes behind a running turn is handed to it
once. When the hand-over ends uncertain (here the removal never answers),
it is never sent again and not removed: later sweeps leave it to Codex. */
#[tokio::test]
async fn an_uncertain_hand_over_is_never_sent_again() {
    let mut s = setup(None);
    aged_user_post(&s.node, &s.thread, "q-aged");
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        |r| match r["method"].as_str() {
            Some("thread/queue/delete") => Err(HANG),
            _ => running_turn(r, Ok(json!({"turnId": "t-run"}))),
        },
    );
    s.node.start().await;
    // Two sweeps: at 30 s (hand-over, then the removal times out) and at 60 s.
    tokio::time::sleep(Duration::from_secs(66)).await;
    let seen = methods(&mut requests);
    assert_eq!(count(&seen, "turn/steer"), 1, "{seen:?}");
    assert_eq!(count(&seen, "thread/queue/delete"), 1, "{seen:?}");
    let steer = seen.iter().find(|r| r["method"] == "turn/steer").unwrap();
    assert_eq!(steer["params"]["expectedTurnId"], "t-run");
    let saved = fs::read_to_string(s.node.data().join("steered.json")).unwrap();
    assert!(
        saved.contains("q-aged") && saved.contains("tried"),
        "{saved}"
    );
    s.node.stop().await;
}

/* REQ-015: When the turn took the post but Codex did not remove it from its
queue, only the removal is retried on later sweeps, also after a restart
(the record is kept in steered.json); the post is never handed over again. */
#[tokio::test]
async fn a_failed_removal_is_retried_across_restarts() {
    let mut s = setup(None);
    aged_user_post(&s.node, &s.thread, "q-aged");
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        |r| match r["method"].as_str() {
            Some("thread/queue/delete") => Err("queue is busy"),
            _ => running_turn(r, Ok(json!({"turnId": "t-run"}))),
        },
    );
    s.node.start().await;
    tokio::time::sleep(Duration::from_secs(66)).await;
    let seen = methods(&mut requests);
    assert_eq!(count(&seen, "turn/steer"), 1, "{seen:?}");
    assert_eq!(count(&seen, "thread/queue/delete"), 2, "{seen:?}");
    let saved = fs::read_to_string(s.node.data().join("steered.json")).unwrap();
    assert!(
        saved.contains("q-aged") && saved.contains("accepted"),
        "{saved}"
    );

    s.node.stop().await;
    s.node.start().await;
    tokio::time::sleep(Duration::from_secs(36)).await;
    let seen = methods(&mut requests);
    assert_eq!(
        count(&seen, "turn/steer"),
        0,
        "never handed over again: {seen:?}"
    );
    assert_eq!(count(&seen, "thread/queue/delete"), 1, "{seen:?}");
    s.node.stop().await;
}

/// Whether the stand-in reports the loaded thread as waiting on approval.
static APPROVAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// The one thread the stand-in reports as loaded.
static LOADED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/* REQ-042: The 30 s sweep asks the user's Codex app server which threads are
loaded and reads only the live local threads among them: a thread active on
an approval shows "approval" in the session list, and the label goes away
when the thread no longer waits. A live thread that is not loaded is never
read, and no thread is resumed, loaded or started for it. */
#[tokio::test]
async fn the_sweep_shows_a_codex_thread_waiting_on_approval() {
    let s = setup(None);
    // A second live thread that the app server does not have loaded.
    let unloaded = Uuid::new_v4();
    let rollout = s
        .codex_home
        .join("sessions")
        .join(format!("rollout-{unloaded}.jsonl"));
    fs::write(
        &rollout,
        format!("{}\n", json!({"type": "session_meta", "payload": {"id": unloaded, "cwd": "/work/mono", "source": "cli"}})),
    )
    .unwrap();
    let _second = hold(&s.node.home.path().join("tools"), &rollout);
    *LOADED.lock().unwrap() = s.thread.to_string();
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        |r| match r["method"].as_str() {
            Some("thread/loaded/list") => {
                Ok(json!({"data": [LOADED.lock().unwrap().clone()], "nextCursor": null}))
            }
            Some("thread/read") => {
                let flags = if APPROVAL.load(std::sync::atomic::Ordering::SeqCst) {
                    json!(["waitingOnApproval"])
                } else {
                    json!([])
                };
                Ok(
                    json!({"thread": {"id": r["params"]["threadId"], "status": {"type": "active", "activeFlags": flags}}}),
                )
            }
            _ => Ok(json!({})),
        },
    );
    let mut node = s.node;
    node.start().await;
    let page = AdminPage::open(&node).await;
    let (waiting, other) = (format!("codex:{}", s.thread), format!("codex:{unloaded}"));
    wait_for_session(&page, &waiting).await;
    wait_for_session(&page, &other).await;
    let label = async |session: &str| -> Option<String> {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["session_id"] == session)
            .and_then(|s| s["waiting_for"].as_str().map(str::to_owned))
    };
    let until = async |want: Option<&str>| {
        // The sweep runs every 30 s.
        for _ in 0..90 {
            if label(&waiting).await.as_deref() == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("waiting_for never became {want:?}");
    };
    until(Some("approval")).await;
    assert_eq!(label(&other).await, None);
    let seen = methods(&mut requests);
    let reads: Vec<&Value> = seen
        .iter()
        .filter(|r| r["method"] == "thread/read")
        .collect();
    assert!(!reads.is_empty(), "{seen:?}");
    for read in &reads {
        assert_eq!(read["params"]["threadId"], s.thread.to_string(), "{seen:?}");
        assert_eq!(read["params"]["includeTurns"], false, "{seen:?}");
    }
    for request in &seen {
        let method = request["method"].as_str().unwrap_or_default();
        assert!(
            [
                "initialize",
                "initialized",
                "thread/loaded/list",
                "thread/read"
            ]
            .contains(&method),
            "only reads: {seen:?}"
        );
    }
    APPROVAL.store(false, std::sync::atomic::Ordering::SeqCst);
    until(None).await;
    assert_eq!(label(&other).await, None);
    let seen = methods(&mut requests);
    assert!(
        !seen.iter().any(
            |r| r["method"] == "thread/read" && r["params"]["threadId"] == unloaded.to_string()
        ),
        "{seen:?}"
    );
    node.stop().await;
}

/// The Codex queue item the bridge recorded for `message` (REQ-046).
fn recorded_item(node: &Node, message: &str) -> String {
    let history = fs::read_to_string(node.data().join("history.jsonl")).unwrap();
    history
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["message_id"] == message)
        .find_map(|v| v["codex_item"].as_str().map(str::to_owned))
        .expect("a recorded queue item")
}
/// Removes only the item named `q-keep`'s owner wants gone: answers a
/// delete for any item but `q-gone`, which Codex already took.
fn deleting(request: &Value) -> Result<Value, &'static str> {
    match request["method"].as_str() {
        Some("thread/queue/add") => Ok(json!({"queuedSubmission": {
            "id": format!("q-{}", Uuid::new_v4()),
            "clientUserMessageId": request["params"]["clientUserMessageId"],
            "input": request["params"]["input"]
        }})),
        Some("thread/queue/delete") if request["params"]["queuedSubmissionId"] == "q-gone" => {
            Err("no such queued submission")
        }
        _ => Ok(json!({})),
    }
}

/* REQ-046: AC-7..AC-9: a message in a live Codex session's queue offers no
change without the user's app server; with it, opening an edit takes the
item out of Codex's queue (thread/queue/delete) and pauses the message, and
saving queues the new text once with its Message ID line; a message Codex
already took is refused as "already read" and stays queued; an item handed
to a running turn is refused. */
#[tokio::test]
async fn codex_messages_are_taken_out_to_edit() {
    let mut s = setup(None);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let send = async |text: &str| -> String {
        let sent = page
            .ok(json!({"method": "user_send", "session_id": session, "message": text}))
            .await;
        sent["receipt"]["message_id"].as_str().unwrap().to_owned()
    };
    let view = async |id: &str| -> Value {
        page.ok(json!({"method": "messages"})).await["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["message_id"] == id)
            .cloned()
            .unwrap()
    };
    let edit = async |op: &str, id: &str, text: Option<&str>| -> Value {
        let version = view(id).await["version"].clone();
        page.ok(json!({"method": "edit_messages", "op": op, "text": text,
            "items": [{"message_id": id, "version": version}]}))
            .await
    };
    let first = send("first text").await;
    common::eventually("queued", async || {
        (view(&first).await["delivery"]["state"] == "queued").then_some(())
    })
    .await;
    // AC-9: no app server, no change.
    assert_eq!(
        view(&first).await["change"],
        json!({"edit": false, "delete": false, "reason": "in Codex's queue; start the app server to change it"})
    );

    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        deleting,
    );
    let item = recorded_item(&s.node, &first);
    let first_id: Uuid = first.parse().unwrap();
    codex_queue_ids(&s.codex_home, &s.thread, &[(&item, first_id)]);
    assert_eq!(
        view(&first).await["change"],
        json!({"edit": true, "delete": true})
    );
    let opened = edit("open", &first, None).await;
    assert_eq!(
        opened["copies"][0]["view"]["delivery"]["state"], "paused",
        "{opened}"
    );
    let deletes: Vec<Value> = methods(&mut requests)
        .into_iter()
        .filter(|r| r["method"] == "thread/queue/delete")
        .collect();
    assert_eq!(deletes.len(), 1, "{deletes:?}");
    assert_eq!(deletes[0]["params"]["queuedSubmissionId"], item.as_str());
    // AC-7: save queues the new text once, with its Message ID line.
    methods(&mut requests);
    edit("save", &first, Some("edited text")).await;
    common::eventually("queued again", async || {
        (view(&first).await["delivery"]["state"] == "queued").then_some(())
    })
    .await;
    let calls = methods(&mut requests);
    let additions: Vec<_> = calls
        .iter()
        .filter(|r| r["method"] == "thread/queue/add")
        .collect();
    assert_eq!(additions.len(), 1, "queued once: {calls:?}");
    let added = additions[0]["params"]["input"][0]["text"].as_str().unwrap();
    assert!(
        added.contains("edited text") && !added.contains("first text"),
        "{added}"
    );
    assert!(added.contains(&format!("Message ID: {first}")), "{added}");
    assert_ne!(recorded_item(&s.node, &first), item, "a new queue item");

    // AC-8: Codex already took it.
    let taken = send("already read text").await;
    common::eventually("queued", async || {
        (view(&taken).await["delivery"]["state"] == "queued").then_some(())
    })
    .await;
    codex_queue_ids(
        &s.codex_home,
        &s.thread,
        &[("q-gone", taken.parse().unwrap())],
    );
    let refused = edit("open", &taken, None).await;
    assert_eq!(refused["copies"][0]["reason"], "already read", "{refused}");
    assert_eq!(view(&taken).await["delivery"]["state"], "queued");

    // A hand-over to the running turn is never taken out again.
    let handed = send("handed text").await;
    common::eventually("queued", async || {
        (view(&handed).await["delivery"]["state"] == "queued").then_some(())
    })
    .await;
    let handed_item = recorded_item(&s.node, &handed);
    codex_queue_ids(
        &s.codex_home,
        &s.thread,
        &[(&handed_item, handed.parse().unwrap())],
    );
    fs::write(
        s.node.data().join("steered.json"),
        json!({handed_item.clone(): {"thread": s.thread, "state": "tried"}}).to_string(),
    )
    .unwrap();
    let refused = edit("open", &handed, None).await;
    assert_eq!(
        refused["copies"][0]["reason"], "already handed to the running turn",
        "{refused}"
    );
    assert!(
        !methods(&mut requests)
            .iter()
            .any(|r| r["method"] == "thread/queue/delete"
                && r["params"]["queuedSubmissionId"] == handed_item.as_str())
    );
    s.node.stop().await;
}

/* REQ-046: a copy taken out of Codex's queue is settled even when another
copy of the same request changed meanwhile: the request is a conflict,
the taken copy is paused (not left "queued" in no queue), and it can be
saved and queued again. */
#[tokio::test]
async fn a_conflict_after_a_take_keeps_the_taken_copy() {
    let sockets = tempfile::Builder::new()
        .prefix("sb-ec-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let inbox = dir.join("a.sock");
    // Nobody listens: the Claude copy stays pending.
    // A regular file, not a socket: discovery lists the session, since the path
    // exists (src/discovery/native.rs:420), and every connect is refused before
    // any connect(2) (src/platform/unix.rs:92, :64-71), so its messages stay
    // pending (src/transport.rs:127-133). A listener bound and dropped instead
    // can be inherited by a parallel test's child on macOS, which has no
    // SOCK_CLOEXEC, and then accepts (#89).
    fs::write(&inbox, "").unwrap();
    let mut s = setup(Some(&inbox));
    s.node
        .env
        .push(("SESSION_BRIDGE_TEST_EDIT_PAUSE_MS".into(), "1500".into()));
    let _requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        agreeing,
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let codex = format!("codex:{}", s.thread);
    wait_for_session(&page, &codex).await;
    let view = async |id: &str| -> Value {
        page.ok(json!({"method": "messages"})).await["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["message_id"] == id)
            .cloned()
            .unwrap()
    };
    let send = async |session: &str, state: &str| -> String {
        let id = page
            .ok(json!({"method": "user_send", "session_id": session, "message": "both copies"}))
            .await["receipt"]["message_id"]
            .as_str()
            .unwrap()
            .to_owned();
        common::eventually(state, async || {
            (view(&id).await["delivery"]["state"] == state).then_some(())
        })
        .await;
        id
    };
    let in_codex = send(&codex, "queued").await;
    let held = send(&s.node.session, "pending").await;
    codex_queue_ids(
        &s.codex_home,
        &s.thread,
        &[(
            &recorded_item(&s.node, &in_codex),
            in_codex.parse().unwrap(),
        )],
    );
    let items = json!([
        {"message_id": in_codex, "version": view(&in_codex).await["version"]},
        {"message_id": held, "version": view(&held).await["version"]},
    ]);
    // The open takes the Codex copy out, then waits; meanwhile the held copy is deleted.
    let open = page.call(json!({"method": "edit_messages", "op": "open", "items": items}));
    let delete = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let version = view(&held).await["version"].clone();
        page.ok(json!({"method": "edit_messages", "op": "delete",
            "items": [{"message_id": held, "version": version}]}))
            .await
    };
    let ((status, _), _) = tokio::join!(open, delete);
    assert_eq!(status, 409, "the request saw the changed copy");
    assert_eq!(
        view(&in_codex).await["delivery"]["state"],
        "paused",
        "the taken copy is settled"
    );
    let version = view(&in_codex).await["version"].clone();
    page.ok(
        json!({"method": "edit_messages", "op": "save", "text": "saved after all",
        "items": [{"message_id": in_codex, "version": version}]}),
    )
    .await;
    common::eventually("queued again", async || {
        (view(&in_codex).await["delivery"]["state"] == "queued").then_some(())
    })
    .await;
    s.node.stop().await;
}

/* REQ-004, REQ-032: An immediately absent queue item is uncertain unless
native history confirms the exact submitted attempt. */
#[tokio::test]
async fn a_message_absent_at_first_sweep_is_uncertain() {
    // A Claude session of the node sends: its inbox listens.
    let sockets = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let inbox = dir.join("a.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&inbox).unwrap();
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o600)).unwrap();
    let mut s = setup(Some(&inbox));
    let _requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        accept_tracked_for_absence,
    );
    // An empty queue does not prove a native input receipt.
    codex_queue_ids(&s.codex_home, &s.thread, &[]);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let sent = s
        .node
        .rpc(Request::Send {
            sender: s.node.session.clone(),
            session_id: session.clone(),
            message: "Taken at once".into(),
            project: None,
        })
        .await;
    let Reply::Receipt { receipt } = sent else {
        panic!("{sent:?}")
    };
    assert_eq!(receipt.delivery, session_bridge::domain::Delivery::Queued);
    // The sweep runs 30 s after the bridge started.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(50);
    loop {
        let listed = s
            .node
            .rpc(Request::List {
                sender: Some(s.node.session.clone()),
                project: None,
            })
            .await;
        let Reply::Sessions {
            recent_messages, ..
        } = listed
        else {
            panic!("{listed:?}")
        };
        let mine = recent_messages
            .iter()
            .find(|r| r.message_id == receipt.message_id)
            .expect("the receipt is listed");
        assert_ne!(mine.delivery, session_bridge::domain::Delivery::Delivered);
        if matches!(
            mine.delivery,
            session_bridge::domain::Delivery::Uncertain { .. }
        ) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "still {:?} after the sweep",
            mine.delivery
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    s.node.stop().await;
}

/* REQ-004, REQ-032: Stand-in confirms the exact tracked submission. */
fn accept_tracked_for_absence(request: &Value) -> Result<Value, &'static str> {
    if request["method"] == "thread/queue/add" {
        return Ok(json!({"queuedSubmission": {
            "id": "q-absence",
            "clientUserMessageId": request["params"]["clientUserMessageId"],
            "input": request["params"]["input"]
        }}));
    }
    Ok(json!({}))
}

/* REQ-004, REQ-032: An absent queued item without a native receipt is uncertain, not delivered. */
#[tokio::test]
async fn a_missing_queue_item_is_not_proof_of_receipt() {
    // A Claude session of the node sends: its inbox listens.
    let sockets = tempfile::Builder::new()
        .prefix("sb-wk-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let inbox = dir.join("a.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&inbox).unwrap();
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o600)).unwrap();
    let mut s = setup(Some(&inbox));
    let _requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        accept_tracked_for_absence,
    );
    // An empty queue does not prove a native user input was recorded.
    codex_queue_ids(&s.codex_home, &s.thread, &[]);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let sent = s
        .node
        .rpc(Request::Send {
            sender: s.node.session.clone(),
            session_id: session.clone(),
            message: "Taken at once".into(),
            project: None,
        })
        .await;
    let Reply::Receipt { receipt } = sent else {
        panic!("{sent:?}")
    };
    assert_eq!(receipt.delivery, session_bridge::domain::Delivery::Queued);
    // The sweep runs 30 s after the bridge started.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(50);
    loop {
        let listed = s
            .node
            .rpc(Request::List {
                sender: Some(s.node.session.clone()),
                project: None,
            })
            .await;
        let Reply::Sessions {
            recent_messages, ..
        } = listed
        else {
            panic!("{listed:?}")
        };
        let mine = recent_messages
            .iter()
            .find(|r| r.message_id == receipt.message_id)
            .expect("the receipt is listed");
        assert_ne!(
            mine.delivery,
            session_bridge::domain::Delivery::Delivered,
            "queue absence is not a receipt"
        );
        if matches!(
            mine.delivery,
            session_bridge::domain::Delivery::Uncertain { .. }
        ) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "still {:?} after the sweep",
            mine.delivery
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    s.node.stop().await;
}

/* REQ-035, REQ-032: #69: removing a waiting Codex message takes its item out
of Codex's queue and then marks it removed; a sweep that runs in between,
and finds the item gone, never marks it delivered: it ends removed by the
user. */
#[tokio::test]
async fn a_removed_waiting_message_is_never_marked_delivered() {
    let mut s = setup(None);
    // A window between the queue delete and the removed mark, for a sweep.
    s.node
        .env
        .push(("SESSION_BRIDGE_TEST_REMOVE_PAUSE_MS".into(), "40000".into()));
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        deleting,
    );
    s.node.start().await;
    let started = tokio::time::Instant::now();
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let sent = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "remove me"}))
        .await;
    let id = sent["receipt"]["message_id"].as_str().unwrap().to_owned();
    let state = async || -> Value {
        page.ok(json!({"method": "messages"})).await["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["message_id"] == id.as_str())
            .unwrap()["delivery"]
            .clone()
    };
    let item = recorded_item(&s.node, &id);
    codex_queue_ids(&s.codex_home, &s.thread, &[(&item, id.parse().unwrap())]);
    // The sweep 30 s after the start sees the item in Codex's queue.
    tokio::time::sleep_until(started + Duration::from_secs(33)).await;
    methods(&mut requests);
    let remove = {
        let page = AdminPage {
            port: page.port,
            token: page.token.clone(),
        };
        let body = json!({"method": "remove_waiting", "session_id": session,
            "message_id": id, "queued_id": item});
        tokio::spawn(async move { page.call(body).await })
    };
    // Codex removes the item; the bridge has not marked the message yet.
    common::eventually("the delete reaches Codex", async || {
        let seen = methods(&mut requests);
        seen.iter()
            .any(|r| r["method"] == "thread/queue/delete")
            .then_some(())
    })
    .await;
    codex_queue_ids(&s.codex_home, &s.thread, &[]);
    // The sweep 60 s after the start finds the item gone: not delivered.
    tokio::time::sleep_until(started + Duration::from_secs(64)).await;
    assert_eq!(state().await["state"], "queued", "a sweep marked it");
    let (status, reply) = remove.await.unwrap();
    assert_eq!(status, 200, "{reply}");
    let last = state().await;
    assert_eq!(last["state"], "refused", "{last}");
    assert_eq!(last["reason"], "removed by the user", "{last}");
    s.node.stop().await;
}

/// The delivery state of message `id` as the admin page shows it.
async fn state_of(page: &AdminPage, id: &str) -> String {
    page.ok(json!({"method": "messages"})).await["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["message_id"] == id)
        .map(|m| m["delivery"]["state"].as_str().unwrap().to_owned())
        .unwrap_or_default()
}
/// Whether `session` is listed now.
async fn listed(page: &AdminPage, session: &str) -> bool {
    page.ok(json!({"method": "list", "sender": null, "project": null}))
        .await["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["session_id"] == session)
}

/* REQ-015: A-1 AC-5, F-2 (A1, A2), REQ-050, REQ-038: while Codex's state
probe fails, a Claude session started meanwhile is listed within one round
and a message to it is delivered. Codex was not read since the start, so
its absent session says nothing about who ended: the user's pending and
paused messages to it, saved before, stay pending and paused across
rounds, and it is not listed. */
#[tokio::test]
async fn a_failing_codex_probe_keeps_claude_and_refuses_no_codex_message() {
    let mut s = setup(None);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let codex = format!("codex:{}", s.thread);
    wait_for_session(&page, &codex).await;
    // Codex cannot be run now: the user's messages to it stay pending.
    fs::remove_file(s.node.home.path().join("tools/codex")).unwrap();
    let mut saved = Vec::new();
    for text in ["kept pending", "kept paused"] {
        let id = page
            .ok(json!({"method": "user_send", "session_id": codex, "message": text}))
            .await["receipt"]["message_id"]
            .as_str()
            .unwrap()
            .to_owned();
        common::eventually("pending", async || {
            (state_of(&page, &id).await == "pending").then_some(())
        })
        .await;
        saved.push(id);
    }
    let (pending, paused) = (saved[0].clone(), saved[1].clone());
    let version = page.ok(json!({"method": "messages"})).await["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["message_id"] == paused.as_str())
        .unwrap()["version"]
        .clone();
    let (status, opened) = page
        .call(json!({"method": "edit_messages", "op": "open",
            "items": [{"message_id": paused, "version": version}], "text": null}))
        .await;
    assert_eq!(status, 200, "{opened}");
    assert_eq!(state_of(&page, &paused).await, "paused");
    s.node.stop().await;

    // From the next start on, the Codex state probe fails (its lock folder
    // is a file), and a Claude session starts.
    fs::write(s.codex_home.join("thread-writer-locks"), "not a folder").unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-cp-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let inbox = dir.join("late.sock");
    let listener = UnixListener::bind(&inbox).unwrap();
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o600)).unwrap();
    let late = Uuid::new_v4();
    let record = json!({"pid": std::process::id(), "sessionId": late, "cwd": "/work/mono",
        "messagingSocketPath": inbox, "name": "late-1", "status": "idle", "kind": "interactive"});
    fs::write(
        s.node.home.path().join(".claude/sessions/late.json"),
        record.to_string(),
    )
    .unwrap();
    let late = format!("claude:{late}");
    s.node.start().await;
    let started = std::time::Instant::now();
    let page = AdminPage::open(&s.node).await;
    let mut found = false;
    for _ in 0..200 {
        if listed(&page, &late).await {
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(found, "the Claude session is listed within one round");
    let read = tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut text = String::new();
        let _ = timeout(Duration::from_secs(2), stream.read_to_string(&mut text)).await;
        text
    });
    let sent = page
        .ok(json!({"method": "user_send", "session_id": late, "message": "reached while Codex fails"}))
        .await;
    let id = sent["receipt"]["message_id"].as_str().unwrap().to_owned();
    common::eventually("the Claude message handed over", async || {
        (state_of(&page, &id).await == "queued").then_some(())
    })
    .await;
    let text = timeout(Duration::from_secs(5), read)
        .await
        .unwrap()
        .unwrap();
    assert!(text.contains("reached while Codex fails"), "{text}");

    // More than one round on: nothing to Codex was refused as ended.
    if let Some(left) = Duration::from_millis(4500).checked_sub(started.elapsed()) {
        tokio::time::sleep(left).await;
    }
    assert_eq!(state_of(&page, &pending).await, "pending");
    assert_eq!(state_of(&page, &paused).await, "paused");
    assert!(!listed(&page, &codex).await, "Codex was not read");
    assert!(listed(&page, &late).await);
    s.node.stop().await;
}

/// Sleeps under the arguments it was given, as a Codex client of the app
/// server does: it holds no rollout.
const CLIENT: &str = "#!/bin/sh\nwhile :; do sleep 1; done\n";
/// As npm's `node .../codex` shim: starts the real client as its child
/// (whose pid it writes to `$SB_SHIM_CHILD`) and waits for it.
const SHIM: &str = "#!/bin/sh\nsleep 1000 &\necho $! > \"$SB_SHIM_CHILD\"\nwait\n";

/// A process whose `ps` arguments are `/bin/sh <dir>/<kind>/codex resume
/// --remote unix:// <thread> go`: a Codex client resuming `thread`, leading
/// its own job group as a terminal's job does.
fn client_as(dir: &Path, kind: &str, text: &str, thread: &Uuid) -> tokio::process::Command {
    let mut command = in_callers_group(dir, kind, text, thread);
    command.process_group(0);
    command
}
/// As [`client_as`], but in this test's own process group, as a client
/// started by a non-interactive parent is.
fn in_callers_group(dir: &Path, kind: &str, text: &str, thread: &Uuid) -> tokio::process::Command {
    let script = dir.join(kind).join("codex");
    if !script.exists() {
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        fs::write(&script, text).unwrap();
    }
    let mut command = tokio::process::Command::new("/bin/sh");
    command
        .arg(&script)
        .args(["resume", "--remote", "unix://"])
        .arg(thread.to_string())
        .arg("go")
        .kill_on_drop(true);
    command
}
fn client_of(dir: &Path, thread: &Uuid) -> Child {
    client_as(dir, "client", CLIENT, thread).spawn().unwrap()
}
/// A shim client of `thread` (leading its own group when `leads`) and the
/// pid of the child it started.
fn shim_client_of(dir: &Path, thread: &Uuid, leads: bool) -> (Child, u32) {
    let file = dir.join(format!("shim-child-{thread}"));
    let mut command = if leads {
        client_as(dir, "shim", SHIM, thread)
    } else {
        in_callers_group(dir, "shim", SHIM, thread)
    };
    let shim = command.env("SB_SHIM_CHILD", &file).spawn().unwrap();
    let child = common_wait(|| fs::read_to_string(&file).ok()?.trim().parse().ok());
    (shim, child)
}
/// `found()` once it gives a value, within 5 s.
fn common_wait<T>(found: impl Fn() -> Option<T>) -> T {
    let started = std::time::Instant::now();
    loop {
        if let Some(value) = found() {
            return value;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "not in time");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A process named as the Codex app server (`codex-app-server`) holding
/// the rollout of a new thread in `codex_home`, as the app server holds
/// its threads; the thread's id and the holder.
fn app_server_thread(dir: &Path, codex_home: &Path) -> (Uuid, Child) {
    let thread = Uuid::new_v4();
    let rollout = codex_home
        .join("sessions")
        .join(format!("rollout-{thread}.jsonl"));
    fs::write(
        &rollout,
        format!("{}\n", json!({"type": "session_meta", "payload": {"id": thread, "cwd": "/work/mono", "source": "vscode"}})),
    )
    .unwrap();
    let script = dir.join("codex-app-server");
    if !script.exists() {
        fs::write(&script, HOLD).unwrap();
    }
    let ready = dir.join(format!("held-{thread}"));
    let holder = tokio::process::Command::new("/bin/sh")
        .arg(&script)
        .arg(&rollout)
        .arg(&ready)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let started = std::time::Instant::now();
    while !ready.exists() {
        assert!(started.elapsed() < Duration::from_secs(5), "not held");
        std::thread::sleep(Duration::from_millis(20));
    }
    (thread, holder)
}

/// The thread whose running turn the stand-in app server will not stop.
static REFUSE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// A launch record for `thread` naming `client` as its client pid.
fn client_record(name: &str, client: u32) -> Value {
    json!({"agent": "codex", "role": "qa", "by_user": false, "flags": "",
        "cwd": "/work/mono", "name": name, "prompt": "go", "client_pid": client,
        // Seen now: records not seen for 30 days are dropped.
        "last_seen": std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()})
}

/* REQ-028: #82 S5 (B-4, B-6, B-7 and root's notes): closing a Codex session
of the app server ends its own client, a shim with the child it started,
after Codex stopped the running turn; the app server and the other sessions'
clients keep running. A session whose client ended after it was listed is
refused by the app-server rule once a round saw it end, one whose recorded
pid is another thread's client is refused, a refused interrupt signals
nothing, and a session that holds root is refused first; nothing is
signalled in each. A client that does not lead its own group is ended
alone, never with its group (this test's). The client pids come from
launches.json at the bridge's start and again after a restart of the
bridge. */
#[tokio::test]
async fn close_ends_only_a_sessions_own_codex_client() {
    let mut node = Node::new("cl", None);
    let codex_home = node.home.path().join(".codex");
    let tools = node.home.path().join("tools");
    fs::create_dir_all(codex_home.join("sessions")).unwrap();
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("codex"), CODEX).unwrap();
    fs::set_permissions(tools.join("codex"), fs::Permissions::from_mode(0o755)).unwrap();
    node.env.push((
        "SESSION_BRIDGE_CODEX_BIN".into(),
        tools.join("codex").display().to_string(),
    ));
    let mut requests = app_server(
        &session_bridge::codex_wake::control_socket(&codex_home),
        |r| match (r["method"].as_str(), r["params"]["threadId"].as_str()) {
            (Some("thread/turns/list"), _) => {
                Ok(json!({"data": [{"id": "t-run", "status": "inProgress"}], "nextCursor": null}))
            }
            // Codex will not stop the turn of the thread in REFUSE.
            (Some("turn/interrupt"), Some(t)) if REFUSE.lock().unwrap().as_deref() == Some(t) => {
                Err("turn is not interruptible")
            }
            _ => Ok(json!({})),
        },
    );
    let (own, mut own_server) = app_server_thread(&tools, &codex_home);
    let (ended, _ended_server) = app_server_thread(&tools, &codex_home);
    let (borrowed, _borrowed_server) = app_server_thread(&tools, &codex_home);
    let (stuck, _stuck_server) = app_server_thread(&tools, &codex_home);
    let (boss, _boss_server) = app_server_thread(&tools, &codex_home);
    let (plain, _plain_server) = app_server_thread(&tools, &codex_home);
    *REFUSE.lock().unwrap() = Some(stuck.to_string());
    let (mut own_client, own_child) = shim_client_of(&tools, &own, true);
    let mut elsewhere = client_of(&tools, &Uuid::new_v4());
    let mut stuck_client = client_of(&tools, &stuck);
    let mut boss_client = client_of(&tools, &boss);
    let (mut plain_client, plain_child) = shim_client_of(&tools, &plain, false);
    let mut gone = client_of(&tools, &ended);
    let gone_pid = gone.id().unwrap();
    let pid = |c: &Child| c.id().unwrap();
    fs::create_dir_all(node.data()).unwrap();
    fs::set_permissions(node.data(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        node.data().join("launches.json"),
        json!({"sessions": {
            format!("codex:{own}"): client_record("own", pid(&own_client)),
            format!("codex:{ended}"): client_record("ended", gone_pid),
            format!("codex:{borrowed}"): client_record("borrowed", pid(&elsewhere)),
            format!("codex:{stuck}"): client_record("stuck", pid(&stuck_client)),
            format!("codex:{boss}"): client_record("boss", pid(&boss_client)),
            format!("codex:{plain}"): client_record("plain", pid(&plain_client)),
        }})
        .to_string(),
    )
    .unwrap();
    node.start().await;
    let page = AdminPage::open(&node).await;
    for thread in [own, ended, borrowed, stuck, boss, plain] {
        wait_for_session(&page, &format!("codex:{thread}")).await;
    }
    let close = async |thread: &Uuid| {
        page.call(json!({"method": "close", "session_id": format!("codex:{thread}")}))
            .await
            .1
    };
    // Not yet reaped: a zombie still answers kill(pid, 0).
    let running = |c: &mut Child| c.try_wait().unwrap().is_none();
    methods(&mut requests);

    // The client ends after the session was listed with it: from the next
    // round on the session has none, and the app server's pid is refused.
    gone.kill().await.unwrap();
    gone.wait().await.unwrap();
    common::eventually("the ended client is no longer the session's", async || {
        close(&ended).await["message"]
            .as_str()?
            .ends_with("runs in the shared Codex app server; close it in its terminal")
            .then_some(())
    })
    .await;
    let refused = close(&borrowed).await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .ends_with("has no Codex client of its own any more; close it in its terminal"),
        "{refused}"
    );
    assert!(
        running(&mut elsewhere),
        "another thread's client is never ended"
    );
    let refused = close(&stuck).await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("turn is not interruptible; nothing was closed"),
        "{refused}"
    );
    assert!(running(&mut stuck_client));
    page.ok(
        json!({"method": "assign_role", "session_id": format!("codex:{boss}"), "role": "root"}),
    )
    .await;
    let refused = close(&boss).await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .ends_with("holds root; the bridge does not close or restart it"),
        "{refused}"
    );
    assert!(running(&mut boss_client));
    let asked: Vec<Value> = methods(&mut requests)
        .into_iter()
        .filter(|r| r["method"] == "turn/interrupt")
        .collect();
    assert_eq!(asked.len(), 1, "only the stuck thread was asked: {asked:?}");
    assert_eq!(asked[0]["params"]["threadId"], stuck.to_string());

    // The control: a client that does not lead its own group (started by a
    // non-interactive parent, here in this test's group) gets the single
    // SIGTERM only, never its group's; its child may outlive it.
    page.ok(json!({"method": "close", "session_id": format!("codex:{plain}")}))
        .await;
    common::eventually("the plain shim ended", async || {
        (!running(&mut plain_client)).then_some(())
    })
    .await;
    // SAFETY: ends the child this test's shim left behind.
    unsafe { libc::kill(plain_child as i32, libc::SIGKILL) };
    methods(&mut requests);

    // After a restart of the bridge the client pid is read again.
    node.stop().await;
    node.start().await;
    let page = AdminPage::open(&node).await;
    wait_for_session(&page, &format!("codex:{own}")).await;
    page.ok(json!({"method": "close", "session_id": format!("codex:{own}")}))
        .await;
    common::eventually("the own client and its child ended", async || {
        (!running(&mut own_client) && !session_bridge::discovery::is_alive(own_child)).then_some(())
    })
    .await;
    let asked: Vec<Value> = methods(&mut requests)
        .into_iter()
        .filter(|r| r["method"] == "turn/interrupt")
        .collect();
    assert_eq!(
        asked
            .iter()
            .map(|r| r["params"].clone())
            .collect::<Vec<_>>(),
        [json!({"threadId": own.to_string(), "turnId": "t-run"})]
    );
    for (who, process) in [
        ("the app server", &mut own_server),
        ("another thread's client", &mut elsewhere),
        ("the stuck client", &mut stuck_client),
        ("the root client", &mut boss_client),
    ] {
        assert!(running(process), "{who} keeps running");
    }
    node.stop().await;
}

/// Stand-in terminal: <title> <command...>, run in the background; a
/// *-hold-* session is only recorded, so its launch never claims.
const TERMINAL: &str = "#!/bin/sh\ntitle=$1; shift\ncase \"$title\" in *-hold-*) if [ -f \"$SB_TEST_LOGS/fail-held\" ]; then exit 1; fi; if [ ! -f \"$SB_TEST_LOGS/allow-held\" ]; then printf '%s\\n' \"$@\" >\"$SB_TEST_LOGS/held\"; exit 0; fi;; esac\n\"$@\" >\"$SB_TEST_LOGS/$title.log\" 2>&1 </dev/null &\n";
/// Stand-in Codex for a restart's new client: answers `codex queue`, and
/// otherwise stays alive under its arguments (`resume ... <thread>`).
const RESUMING: &str = "#!/bin/sh\nif [ \"$1\" = queue ]; then echo \"$@\" >> \"$SB_TEST_LOGS/queue\"; echo \"Queued message q-1 for thread $3.\"; exit 0; fi\nwhile :; do sleep 1; done\n";

/* REQ-049, REQ-028: #82 S6 (B-4, root's decision): the user restarts a Codex
session of the app server: the preview names its own client's pid, the
restart ends that client (not the app server), and the session is back once
a new client resumed the same thread and claimed it. A restart whose new
client never claims ends as "did not come back": the app server's pid never
counts as back. That session is away, out of the live set: a message to it
waits as pending, and nothing asks the app server or `codex queue` to start
a turn in its thread. */
#[tokio::test]
async fn restart_ends_a_codex_client_and_waits_for_the_new_one() {
    let mut node = Node::new("rt", None);
    let daemon_log = node.home.path().join("headroom-daemon.log");
    #[cfg(debug_assertions)]
    {
        let fixture = node.home.path().join("headroom.json");
        fs::write(&fixture, r#"{"unknown":"recovery fixture unavailable"}"#).unwrap();
        node.env.push((
            "SESSION_BRIDGE_TEST_HEADROOM".into(),
            fixture.display().to_string(),
        ));
    }
    let codex_home = node.home.path().join(".codex");
    let tools = node.home.path().join("tools");
    let logs = node.home.path().join("logs");
    for dir in [codex_home.join("sessions"), tools.clone(), logs.clone()] {
        fs::create_dir_all(dir).unwrap();
    }
    let script = |name: &str, text: &str| {
        let path = tools.join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    };
    node.env.extend([
        ("SESSION_BRIDGE_CODEX_BIN".into(), script("codex", RESUMING)),
        (
            "SESSION_BRIDGE_TERMINAL".into(),
            script("terminal", TERMINAL),
        ),
        ("SB_TEST_LOGS".into(), logs.display().to_string()),
        ("SESSION_BRIDGE_TEST_RESTART_WINDOW_SECS".into(), "8".into()),
    ]);
    let mut requests = app_server(
        &session_bridge::codex_wake::control_socket(&codex_home),
        |request| {
            if request["method"] == "config/read" {
                Ok(json!({"config": {}}))
            } else {
                agreeing(request)
            }
        },
    );
    let (back, mut back_server) = app_server_thread(&tools, &codex_home);
    let (lost, mut lost_server) = app_server_thread(&tools, &codex_home);
    let back_client = client_of(&tools, &back);
    let lost_client = client_of(&tools, &lost);
    let (old, lost_pid) = (back_client.id().unwrap(), lost_client.id().unwrap());
    // Reaped as soon as they end, as a terminal's shell reaps its job: a
    // zombie would still answer the restart's exit check.
    let reaped = |mut client: Child| tokio::spawn(async move { client.wait().await });
    let (back_exit, lost_exit) = (reaped(back_client), reaped(lost_client));
    let (back_id, lost_id) = (format!("codex:{back}"), format!("codex:{lost}"));
    fs::create_dir_all(node.data()).unwrap();
    fs::set_permissions(node.data(), fs::Permissions::from_mode(0o700)).unwrap();
    let records = node.data().join("launches.json");
    // A restart opens its terminal in the record's directory.
    let work = node.home.path().join("work").join("mono");
    fs::create_dir_all(&work).unwrap();
    let in_work = |mut record: Value| {
        record["cwd"] = json!(work);
        record
    };
    fs::write(
        &records,
        json!({"sessions": {
            back_id.clone(): in_work(client_record("mono-qa-1", old)),
            lost_id.clone(): in_work(client_record("mono-hold-1", lost_pid)),
        }})
        .to_string(),
    )
    .unwrap();
    fs::write(
        node.data().join("names.json"),
        json!({"sessions": {back_id.clone(): "mono-qa-1", lost_id.clone(): "mono-hold-1"}})
            .to_string(),
    )
    .unwrap();
    node.start_logged(&daemon_log).await;
    let page = AdminPage::open(&node).await;
    /* REQ-049: Issue #143: QA is a preset; edit its current version. */
    let roles = page.ok(json!({"method": "roles"})).await;
    page.ok(
        json!({"method": "save_role", "name": "qa", "previous": "qa",
        "prompt": "Test it.", "version": roles["files"]["qa"]["version"]}),
    )
    .await;
    page.ok(json!({"method": "save_role", "name": "hold", "prompt": "Test it."}))
        .await;
    /* REQ-049: The lifecycle fixture selects a complete restart policy;
    native-default reset refusals are covered in codex_remote. */
    page.ok(json!({"method": "save_spawn_settings", "codex": {
        "approvals": "on-request", "flags": "-c sandbox_mode=workspace-write"
    }}))
    .await;
    wait_for_session(&page, &back_id).await;
    wait_for_session(&page, &lost_id).await;
    let preview_pid = async |id: &str| -> u32 {
        page.ok(json!({"method": "restart_preview", "session_id": id}))
            .await["pid"]
            .as_u64()
            .unwrap_or(0) as u32
    };
    let running = |c: &mut Child| c.try_wait().unwrap().is_none();
    let recorded = || -> Option<u32> {
        let launches: Value = serde_json::from_slice(&fs::read(&records).ok()?).ok()?;
        launches["sessions"][&back_id]["client_pid"]
            .as_u64()
            .map(|p| p as u32)
    };

    assert_eq!(preview_pid(&back_id).await, old, "the client's pid");
    page.ok(json!({"method": "user_restart", "session_id": back_id, "pid": old, "role": "qa"}))
        .await;
    common::eventually("the old client ended", async || {
        back_exit.is_finished().then_some(())
    })
    .await;
    let new = common::eventually("the new client claimed", async || {
        recorded().filter(|p| *p != old)
    })
    .await;
    common::eventually("back under the new client", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        let row = listed["sessions"]
            .as_array()?
            .iter()
            .find(|s| s["session_id"] == back_id.as_str())?
            .clone();
        (row["status"] != "restarting" && preview_pid(&back_id).await == new).then_some(())
    })
    .await;
    let resumed = fs::read_to_string(logs.join("mono-qa-1.log")).unwrap_or_default();
    assert!(!resumed.contains("rror"), "{resumed}");
    assert!(session_bridge::discovery::is_alive(new));

    assert!(methods(&mut requests).iter().any(|request| {
        request["method"] == "thread/settings/update"
            && request["params"]
                == json!({
                    "threadId": back.to_string(), "approvalPolicy": "on-request",
                    "sandboxPolicy": {"type": "workspaceWrite"}, "approvalsReviewer": "user"
                })
    }));

    assert_eq!(preview_pid(&lost_id).await, lost_pid);
    page.ok(
        json!({"method": "user_restart", "session_id": lost_id, "pid": lost_pid, "role": "hold"}),
    )
    .await;
    common::eventually("did not come back", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        listed["sessions"]
            .as_array()?
            .iter()
            .any(|s| s["session_id"] == lost_id.as_str() && s["status"] == "did not come back")
            .then_some(())
    })
    .await;
    assert!(lost_exit.is_finished(), "its old client was ended");
    /* REQ-057: Issue #110: a lost session assigned root remains protected
    in the list, preview, restart, and close. */
    page.ok(json!({"method": "assign_role", "session_id": lost_id, "role": "root"}))
        .await;
    let listed = page
        .ok(json!({"method": "list", "sender": null, "project": null}))
        .await;
    let lost_row = listed["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["session_id"] == lost_id.as_str())
        .unwrap();
    assert_eq!(lost_row["restart"]["holds_root"], true, "{lost_row}");
    let preview = page
        .ok(json!({"method": "restart_preview", "session_id": lost_id}))
        .await;
    assert!(
        preview["refused"]
            .as_str()
            .unwrap_or_default()
            .contains("holds root"),
        "{preview}"
    );
    for request in [
        json!({"method": "user_restart", "session_id": lost_id, "pid": 0, "role": "root"}),
        json!({"method": "close", "session_id": lost_id}),
    ] {
        let (_, reply) = page.call(request).await;
        assert_eq!(reply["result"], "error", "{reply}");
        assert!(
            reply["message"]
                .as_str()
                .unwrap_or_default()
                .contains("holds root"),
            "{reply}"
        );
    }
    page.ok(json!({"method": "assign_role", "session_id": lost_id, "role": "hold"}))
        .await;
    /* REQ-049: Issue #110: a lost bridge-started client can be safely retried. */
    let retry = page
        .ok(json!({"method": "restart_preview", "session_id": lost_id}))
        .await;
    assert!(
        retry["refused"].is_null(),
        "lost client must offer a retry: {retry}"
    );
    assert!(
        retry["record"].is_object(),
        "retry keeps its launch record: {retry}"
    );
    /* REQ-028, REQ-049: A remembered failed restart is visible but cannot
    authorize a control request as a live caller. */
    for request in [
        Request::Spawn {
            sender: Some(lost_id.clone()),
            project: None,
            agent: None,
            role: "qa".into(),
            model: None,
            effort: None,
            note: None,
        },
        Request::Close {
            sender: Some(lost_id.clone()),
            session_id: back_id.clone(),
        },
    ] {
        let refused = node.rpc(request).await;
        assert!(
            matches!(&refused, Reply::Error { message }
                if message == "The calling session is not live on this laptop"),
            "{refused:?}"
        );
    }
    // Away, not ended: a message waits, and no turn starts in its thread.
    methods(&mut requests);
    let sent = page
        .ok(json!({"method": "user_send", "session_id": lost_id, "message": "Still there?"}))
        .await;
    let id = sent["receipt"]["message_id"].as_str().unwrap().to_owned();
    assert_eq!(sent["receipt"]["delivery"]["state"], "pending", "{sent}");
    assert_eq!(
        sent["receipt"]["delivery"]["reason"],
        "mono-hold-1 did not come back from its restart"
    );
    // Over a few rounds it stays pending, and the app server is never asked.
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(state_of(&page, &id).await, "pending");
    let lost_thread = lost.to_string();
    let asked: Vec<Value> = methods(&mut requests)
        .into_iter()
        .filter(|r| r["params"]["threadId"] == lost_thread.as_str())
        .collect();
    assert!(asked.is_empty(), "{asked:?}");
    let queued = fs::read_to_string(logs.join("queue")).unwrap_or_default();
    assert!(!queued.contains(&lost_thread), "{queued}");
    assert!(
        page.ok(json!({"method": "list", "sender": null, "project": null}))
            .await["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session_id"] == lost_id.as_str() && s["status"] == "did not come back"),
        "still listed so"
    );
    /* REQ-049: Issue #110: retry resumes the same thread and releases only
    its pending message after a new client claims it. */
    /* REQ-049: Issue #110: a failed recovery remains away and pending. */
    fs::write(logs.join("fail-held"), "").unwrap();
    let (_status, refused) = page
        .call(json!({"method": "user_restart", "session_id": lost_id, "pid": 0, "role": "hold"}))
        .await;
    assert_eq!(refused["result"], "error", "{refused}");
    assert!(
        refused["message"]
            .as_str()
            .unwrap_or_default()
            .contains("did not restart"),
        "{refused}"
    );
    fs::remove_file(logs.join("fail-held")).unwrap();
    common::eventually("failed recovery stays away", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        listed["sessions"]
            .as_array()?
            .iter()
            .any(|s| s["session_id"] == lost_id.as_str() && s["status"] == "did not come back")
            .then_some(())
    })
    .await;
    assert_eq!(state_of(&page, &id).await, "pending");
    /* REQ-049: Issue #110: discovery held past the retry deadline cannot
    turn a pending message into a refusal before it resolves the thread. */
    let fifo = node.home.path().join(".claude/sessions/blocked.json");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    let (opened_tx, opened_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let blocked_fifo = fifo.clone();
    let writer = std::thread::spawn(move || {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(blocked_fifo)
            .unwrap();
        let _ = opened_tx.send(());
        let _ = release_rx.recv();
        drop(file);
    });
    timeout(Duration::from_secs(8), opened_rx)
        .await
        .unwrap()
        .unwrap();
    // Produce a fresh unclaimed token, and let its window expire while
    // discovery is held. The next retry must revoke that token itself.
    let retry = json!({"method": "user_restart", "session_id": lost_id, "pid": 0, "role": "hold"});
    let (a, b) = tokio::join!(page.call(retry.clone()), page.call(retry));
    let replies = [a.1, b.1];
    assert_eq!(
        replies
            .iter()
            .filter(|r| r["result"] == "restarting")
            .count(),
        1,
        "{replies:?}"
    );
    assert_eq!(
        replies.iter().filter(|r| r["result"] == "error").count(),
        1,
        "{replies:?}"
    );
    tokio::time::sleep(Duration::from_secs(10)).await;
    let during_blocked_discovery = state_of(&page, &id).await;
    let sent_during_block = page
        .ok(json!({"method": "user_send", "session_id": lost_id, "message": "Still waiting?"}))
        .await;
    fs::remove_file(&fifo).unwrap();
    release_tx.send(()).unwrap();
    writer.join().unwrap();
    assert_eq!(during_blocked_discovery, "pending");
    assert_eq!(
        sent_during_block["receipt"]["delivery"]["state"], "pending",
        "{sent_during_block}"
    );
    common::eventually("the unclaimed retry is lost", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        listed["sessions"]
            .as_array()?
            .iter()
            .any(|s| s["session_id"] == lost_id.as_str() && s["status"] == "did not come back")
            .then_some(())
    })
    .await;
    let first_launch = fs::read_to_string(logs.join("held")).unwrap();
    fs::write(logs.join("allow-held"), "").unwrap();
    #[cfg(debug_assertions)]
    let before_recovery = fs::read_to_string(&daemon_log)
        .unwrap()
        .matches("would refuse restart")
        .count();
    page.ok(json!({"method": "user_restart", "session_id": lost_id, "pid": 0, "role": "hold"}))
        .await;
    let recovered = common::eventually("the lost client claimed again", async || {
        let launches: Value = serde_json::from_slice(&fs::read(&records).ok()?).ok()?;
        let pid = launches["sessions"][&lost_id]["client_pid"].as_u64()? as u32;
        (pid != lost_pid).then_some(pid)
    })
    .await;
    #[cfg(debug_assertions)]
    {
        let observed = fs::read_to_string(&daemon_log).unwrap();
        assert!(
            observed.matches("would refuse restart").count() > before_recovery
                && observed.contains("recovery fixture unavailable"),
            "{observed}"
        );
    }
    common::eventually("the pending message is queued", async || {
        (state_of(&page, &id).await == "queued").then_some(())
    })
    .await;
    let old_args: Vec<&str> = first_launch.lines().skip(1).collect();
    let late = node.cli(&old_args).await;
    assert!(
        !late.status.success(),
        "old launch must not claim after retry"
    );
    assert!(
        String::from_utf8_lossy(&late.stderr).contains("unknown or expired"),
        "{late:?}"
    );
    let recovered_line = session_bridge::spawn::process::command_line(recovered)
        .await
        .unwrap();
    assert!(recovered_line.contains(&lost_thread), "{recovered_line}");
    /* REQ-049: Issue #110: closing another lost restart ends its mark
    without terminating the shared app server. */
    fs::remove_file(logs.join("allow-held")).unwrap();
    common::eventually("the recovered client is restartable", async || {
        (preview_pid(&lost_id).await == recovered).then_some(())
    })
    .await;
    page.ok(
        json!({"method": "user_restart", "session_id": lost_id, "pid": recovered, "role": "hold"}),
    )
    .await;
    common::eventually("the client is lost again", async || {
        let listed = page
            .ok(json!({"method": "list", "sender": null, "project": null}))
            .await;
        listed["sessions"]
            .as_array()?
            .iter()
            .any(|s| s["session_id"] == lost_id.as_str() && s["status"] == "did not come back")
            .then_some(())
    })
    .await;
    let second_launch = fs::read_to_string(logs.join("held")).unwrap();
    /* REQ-049: Issue #110: a simultaneous retry and close has one winner. */
    let retry = page
        .call(json!({"method": "user_restart", "session_id": lost_id, "pid": 0, "role": "hold"}));
    let close = page.call(json!({"method": "close", "session_id": lost_id}));
    let (retry, close) = tokio::join!(retry, close);
    let replies = [retry.1, close.1];
    assert_eq!(
        replies
            .iter()
            .filter(|r| r["result"] == "restarting" || r["result"] == "closed")
            .count(),
        1,
        "{replies:?}"
    );
    assert_eq!(
        replies.iter().filter(|r| r["result"] == "error").count(),
        1,
        "{replies:?}"
    );
    if replies.iter().any(|r| r["result"] == "restarting") {
        common::eventually("the winning retry remains unclaimed", async || {
            let listed = page
                .ok(json!({"method": "list", "sender": null, "project": null}))
                .await;
            listed["sessions"]
                .as_array()?
                .iter()
                .any(|s| s["session_id"] == lost_id.as_str() && s["status"] == "did not come back")
                .then_some(())
        })
        .await;
        let last_launch = fs::read_to_string(logs.join("held")).unwrap();
        page.ok(json!({"method": "close", "session_id": lost_id}))
            .await;
        let args: Vec<&str> = last_launch.lines().skip(1).collect();
        let late = node.cli(&args).await;
        assert!(
            !late.status.success()
                && String::from_utf8_lossy(&late.stderr).contains("unknown or expired"),
            "{late:?}"
        );
    }
    let old_args: Vec<&str> = second_launch.lines().skip(1).collect();
    let late = node.cli(&old_args).await;
    assert!(
        !late.status.success(),
        "old launch must not claim after close"
    );
    assert!(
        String::from_utf8_lossy(&late.stderr).contains("unknown or expired"),
        "{late:?}"
    );
    assert!(
        running(&mut lost_server),
        "closing must leave the app server running"
    );
    let listed = page
        .ok(json!({"method": "list", "sender": null, "project": null}))
        .await;
    assert!(
        !listed["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["session_id"] == lost_id.as_str()),
        "{listed}"
    );
    for (who, server) in [("back", &mut back_server), ("lost", &mut lost_server)] {
        assert!(running(server), "the app server of {who} keeps running");
    }
    // SAFETY: ends the new client the stand-in terminal started.
    unsafe { libc::kill(new as i32, libc::SIGTERM) };
    node.stop().await;
}

/* REQ-004, REQ-032: Without a socket, a single CLI enqueue remains available
and is durably marked untracked before it can return. */
#[tokio::test]
async fn cli_fallback_is_queued_and_never_uses_a_tracked_attempt() {
    let mut s = setup(None);
    let checker = r#"#!/usr/bin/env python3
import json, os, pathlib, sys
root = pathlib.Path(os.environ['ATTEMPT_ROOT'])
files = list(root.glob('*.json'))
if len(files) != 1 or json.loads(files[0].read_text()).get('tracked') is not False:
    print('CLI mode was not durably recorded', file=sys.stderr)
    sys.exit(1)
(root / 'checked-before-cli').write_text('yes')
with open(os.environ['CODEX_HOME'] + '/queue-calls.txt', 'a') as calls:
    calls.write('--thread\n')
print('Queued message q-1 for thread ' + sys.argv[3] + '.')
"#;
    fs::write(s.node.home.path().join("tools/codex"), checker).unwrap();
    s.node.env.push((
        "ATTEMPT_ROOT".into(),
        s.node.data().join("codex-attempts").display().to_string(),
    ));
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let sent = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "offline fallback"}))
        .await;
    let id = sent["receipt"]["message_id"].as_str().unwrap();
    assert_eq!(sent["receipt"]["delivery"]["state"], "queued", "{sent}");
    let saved: Value = serde_json::from_slice(
        &fs::read(
            s.node
                .data()
                .join("codex-attempts")
                .join(format!("{id}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(saved["tracked"], false);
    assert!(
        s.node
            .data()
            .join("codex-attempts/checked-before-cli")
            .exists()
    );
    let calls = fs::read_to_string(s.codex_home.join("queue-calls.txt")).unwrap();
    assert_eq!(calls.matches("--thread").count(), 1);
    s.node.stop().await;
}

/* REQ-004, REQ-032: A lost queue/add reply never triggers a CLI fallback. */
#[tokio::test]
async fn lost_socket_enqueue_response_is_uncertain_without_cli_retry() {
    fn lost(request: &Value) -> Result<Value, &'static str> {
        if request["method"] == "thread/queue/add" {
            Err(HANG)
        } else {
            Ok(json!({}))
        }
    }
    let mut s = setup(None);
    let _requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        lost,
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let sent = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "lost response"}))
        .await;
    assert_eq!(sent["receipt"]["delivery"]["state"], "uncertain", "{sent}");
    assert!(!s.codex_home.join("queue-calls.txt").exists());
    s.node.stop().await;
}

/* REQ-004, REQ-032: Native queue acceptance is not a receipt; a matching
user item in native history can reconcile an uncertain delivery. */
#[tokio::test]
async fn native_history_confirms_only_the_current_attempt() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    let mut s = setup(None);
    let socket = s
        .codex_home
        .join("app-server-control/app-server-control.sock");
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(&socket).unwrap();
    let input = Arc::new(Mutex::new(None::<Value>));
    let valid = Arc::new(AtomicBool::new(false));
    let submissions = Arc::new(AtomicUsize::new(0));
    let saved = input.clone();
    let show_valid = valid.clone();
    let submission_count = submissions.clone();
    let server = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let request: Value = serde_json::from_str(&text).unwrap();
                let Some(id) = request.get("id") else {
                    continue;
                };
                let result = match request["method"].as_str() {
                    Some("thread/queue/add") => {
                        submission_count.fetch_add(1, Ordering::SeqCst);
                        *saved.lock().unwrap() = Some(request["params"].clone());
                        json!({"queuedSubmission": {"id": "q-1", "clientUserMessageId": request["params"]["clientUserMessageId"], "input": request["params"]["input"]}})
                    }
                    Some("thread/turns/list") => {
                        let attempt = saved.lock().unwrap().clone();
                        match attempt {
                            Some(attempt) => json!({"data": [{"id": "turn-1", "items": [{
                                "type": "userMessage", "id": "item-1",
                                "clientId": if show_valid.load(Ordering::SeqCst) { attempt["clientUserMessageId"].clone() } else { json!("old-attempt") },
                                "content": attempt["input"].clone()
                            }]}], "nextCursor": null}),
                            None => json!({"data": [], "nextCursor": null}),
                        }
                    }
                    _ => json!({}),
                };
                ws.send(Message::text(
                    json!({"id": id, "result": result}).to_string(),
                ))
                .await
                .unwrap();
            }
        }
    });
    codex_queue_ids(&s.codex_home, &s.thread, &[]);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    let session = format!("codex:{}", s.thread);
    wait_for_session(&page, &session).await;
    let sent = page
        .ok(json!({"method": "user_send", "session_id": session, "message": "receipt test"}))
        .await;
    let id = sent["receipt"]["message_id"].as_str().unwrap();
    assert_eq!(sent["receipt"]["delivery"]["state"], "queued");
    tokio::time::sleep(Duration::from_secs(31)).await;
    common::eventually("queue absence is uncertain", async || {
        (state_of(&page, id).await == "uncertain").then_some(())
    })
    .await;
    let attempt = input.lock().unwrap().clone().expect("queue request");
    assert_eq!(attempt["threadId"], s.thread.to_string());
    assert!(attempt["clientUserMessageId"].as_str().is_some());
    s.node.stop().await;
    valid.store(true, Ordering::SeqCst);
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    wait_for_session(&page, &format!("codex:{}", s.thread)).await;
    assert_eq!(state_of(&page, id).await, "uncertain");
    tokio::time::sleep(Duration::from_secs(31)).await;
    common::eventually("matching native receipt", async || {
        (state_of(&page, id).await == "delivered").then_some(())
    })
    .await;
    assert_eq!(
        submissions.load(Ordering::SeqCst),
        1,
        "uncertain input was never resent"
    );
    s.node.stop().await;
    server.abort();
}

/* REQ-004, REQ-032: A superseded queue cleanup reserves its exact message
before asynchronous deletion, so an edit cannot requeue it in that window. */
#[tokio::test]
async fn superseded_cleanup_blocks_concurrent_edit_until_delete_settles() {
    let mut s = setup(None);
    let data = s.node.data();
    session_bridge::store::ensure_private_dir(&data).unwrap();
    let old = Uuid::new_v4();
    let new = Uuid::new_v4();
    let sender = Uuid::new_v4();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let records = [(old, "q-old", now - 20), (new, "q-new", now - 10)];
    let mut history = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data.join(session_bridge::store::HISTORY))
        .unwrap();
    for (id, item, at) in records {
        let envelope = json!({"message_id": id, "sender": {"provider": "user", "id": sender},
            "recipient": {"provider": "codex", "id": s.thread}, "message": "scheduled input", "project": "mono",
            "delivery": {"state": "queued"}, "created_at": at, "scheduled": true, "codex_item": item, "codex_store": 1});
        std::io::Write::write_all(&mut history, format!("{envelope}\n").as_bytes()).unwrap();
    }
    let attempts = data.join("codex-attempts");
    session_bridge::store::ensure_private_dir(&attempts).unwrap();
    for id in [old, new] {
        let attempt = json!({"thread": s.thread, "socket": s.codex_home.join("app-server-control/app-server-control.sock"),
            "client_id": Uuid::new_v4(), "tracked": false, "text": "untracked CLI input", "receipt": null});
        let path = attempts.join(format!("{id}.json"));
        fs::write(&path, serde_json::to_vec(&attempt).unwrap()).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    codex_queue_ids(&s.codex_home, &s.thread, &[("q-old", old), ("q-new", new)]);
    let mut requests = app_server(
        &s.codex_home
            .join("app-server-control/app-server-control.sock"),
        |request| {
            if request["method"] == "thread/queue/delete" {
                Err(HANG)
            } else {
                Ok(json!({}))
            }
        },
    );
    s.node.start().await;
    let page = AdminPage::open(&s.node).await;
    wait_for_session(&page, &format!("codex:{}", s.thread)).await;
    let deleting = async {
        loop {
            let request = requests.recv().await.expect("stand-in closed");
            if request["method"] == "thread/queue/delete" {
                return request;
            }
        }
    };
    let request = timeout(Duration::from_secs(40), deleting)
        .await
        .expect("cleanup did not start");
    assert_eq!(request["params"]["queuedSubmissionId"], "q-old");
    let messages = page.ok(json!({"method": "messages"})).await;
    let row = messages["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["message_id"] == old.to_string())
        .unwrap();
    let (_, reply) = page.call(json!({"method": "edit_messages", "op": "open", "items": [{"message_id": old, "version": row["version"]}]})).await;
    assert_eq!(reply["result"], "error", "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .contains("being handed over")
    );
    s.node.stop().await;
}
