//! Codex sessions the bridge starts on the user's app server (#82), end to
//! end with stand-ins: a real bridge, the stand-in terminal, a stand-in app
//! server on the control socket that creates and names threads (writing the
//! rollout only once a thread is named, as codex-cli 0.172.0 does, and
//! holding it from a `codex-hold` process), and a stand-in Codex client that
//! records how it was run. Unix only.
#![cfg(unix)]
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use session_bridge::{
    discovery::{self, Session},
    protocol::{Reply, Request},
    spawn::Agent,
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::net::UnixListener;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, eventually};

const TERMINAL: &str = "#!/bin/sh\n# Stand-in terminal: <title> <command...>, run in the background.\ntitle=$1; shift\nif [ -f \"$SB_TEST_LOGS/hold-launch\" ]; then\n  : > \"$SB_TEST_LOGS/launch-waiting\"\n  while [ -f \"$SB_TEST_LOGS/hold-launch\" ]; do sleep 0.05; done\nfi\n\"$@\" >\"$SB_TEST_LOGS/$title.log\" 2>&1 </dev/null &\n";

/// Stand-in Codex client: records its arguments, one JSON array per run,
/// then waits like a terminal client; `codex queue ...` is confirmed at
/// once. It runs as `/bin/sh <tools>/codex resume ...`, so its `ps` line is a
/// client's (S5's is_client_of). It holds no rollout: the app server does.
const CLIENT: &str = r#"#!/bin/sh
python3 -c 'import json, os, sys; open(os.path.join(os.environ["SB_TEST_LOGS"], "clients.jsonl"), "a").write(json.dumps(sys.argv[1:]) + "\n")' "$@"
if [ "$1" = queue ]; then echo "Queued message q-1 for thread $3."; exit 0; fi
while :; do sleep 1; done
"#;

/// Holds its first argument open until killed, as Codex holds a rollout;
/// touches its second argument once the file is held.
const HOLD: &str = "#!/bin/sh\nexec 3<\"$1\"\n: > \"$2\"\nwhile :; do sleep 1 3<&-; done\n";

/// How the stand-in app server fails a thread's creation, while set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fail {
    /// The native server refuses the selected permission policy.
    Permissions,
    /// thread/start is refused with an error.
    Refuse,
    /// thread/start is never answered.
    Hang,
    /// thread/name/set is agreed to but writes no rollout.
    NoRollout,
}

/// One test's stand-in app server: where it keeps threads, the rollout path
/// it reported per thread, what it was asked, and how it behaves.
struct Codex {
    home: PathBuf,
    tools: PathBuf,
    rollouts: Mutex<std::collections::BTreeMap<String, (PathBuf, String)>>,
    requests: Mutex<Vec<Value>>,
    /// The `codex-hold` processes, ended and reaped by [`Holders`].
    holders: Mutex<Vec<std::process::Child>>,
    /// While set, thread/start is answered only after 1 s, so a test can act
    /// while a claim waits for its thread.
    slow_start: AtomicBool,
    fail: Mutex<Option<Fail>>,
}
impl Codex {
    fn count(&self, method: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == method)
            .count()
    }
}

/// Ends and reaps every `codex-hold` process at the test's end, also when it
/// fails.
struct Holders(&'static Codex);
impl Drop for Holders {
    fn drop(&mut self) {
        let mut holders = self.0.holders.lock().unwrap_or_else(|e| e.into_inner());
        for mut holder in holders.drain(..) {
            let _ = holder.kill();
            let _ = holder.wait();
        }
    }
}

/// A live thread named `name` in `cwd`: its rollout and index line, held by
/// a `codex-hold` process, as the app server keeps a named thread.
fn live_thread(codex: &Codex, id: &str, path: &Path, cwd: &str, name: &str) {
    let meta =
        json!({"type": "session_meta", "payload": {"id": id, "cwd": cwd, "source": "vscode"}});
    fs::write(path, format!("{meta}\n")).unwrap();
    let index = codex.home.join("session_index.jsonl");
    let line = json!({"id": id, "thread_name": name, "updated_at": "2026-11-30T00:00:00Z"});
    let mut text = fs::read_to_string(&index).unwrap_or_default();
    text.push_str(&format!("{line}\n"));
    fs::write(&index, text).unwrap();
    let ready = codex.tools.join(format!("held-{id}"));
    let holder = std::process::Command::new("/bin/sh")
        .arg(codex.tools.join("codex-hold"))
        .arg(path)
        .arg(&ready)
        .spawn()
        .unwrap();
    codex.holders.lock().unwrap().push(holder);
    let started = std::time::Instant::now();
    while !ready.exists() {
        assert!(started.elapsed() < Duration::from_secs(5), "not held");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// How the stand-in app server answers: thread/start gives a new id and a
/// rollout path and writes nothing; thread/name/set writes and holds the
/// rollout; everything else is agreed to. `None` is no answer at all; an
/// error is Codex's refusal. [`Fail`] changes that while set.
fn answer(codex: &Codex, request: &Value) -> Option<Result<Value, String>> {
    codex.requests.lock().unwrap().push(request.clone());
    let fail = *codex.fail.lock().unwrap();
    match request["method"].as_str() {
        Some("config/read") => Some(Ok(
            json!({"config": {"approvals_reviewer": "user", "sandbox_workspace_write": {"writable_roots": ["/extra-root"], "network_access": true}}}),
        )),
        Some("thread/settings/update") if fail == Some(Fail::Permissions) => Some(Err(
            "selected permissions are disallowed by native requirements".into(),
        )),
        Some("thread/start") if fail == Some(Fail::Refuse) => {
            Some(Err("thread/start is not allowed here".into()))
        }
        Some("thread/start") if fail == Some(Fail::Hang) => None,
        Some("thread/name/set") if fail == Some(Fail::NoRollout) => Some(Ok(json!({}))),
        Some("thread/start") => {
            if codex.slow_start.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(1));
            }
            let id = Uuid::new_v4().to_string();
            let cwd = request["params"]["cwd"].as_str().unwrap().to_owned();
            let path = codex
                .home
                .join("sessions")
                .join(format!("rollout-{id}.jsonl"));
            codex
                .rollouts
                .lock()
                .unwrap()
                .insert(id.clone(), (path.clone(), cwd));
            Some(Ok(
                json!({"thread": {"id": id, "path": path, "name": null}}),
            ))
        }
        Some("thread/name/set") => {
            let id = request["params"]["threadId"].as_str().unwrap();
            let name = request["params"]["name"].as_str().unwrap();
            let (path, cwd) = codex.rollouts.lock().unwrap()[id].clone();
            live_thread(codex, id, &path, &cwd, name);
            Some(Ok(json!({})))
        }
        _ => Some(Ok(json!({}))),
    }
}

fn app_server(socket: &Path, codex: &'static Codex) {
    fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = UnixListener::bind(socket).unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let request: Value = serde_json::from_str(&text).unwrap();
                    if request.get("id").is_none() {
                        continue;
                    }
                    let reply = match tokio::task::block_in_place(|| answer(codex, &request)) {
                        // Stands for an answer that never comes.
                        None => continue,
                        Some(Ok(result)) => json!({"id": request["id"], "result": result}),
                        Some(Err(why)) => json!({"id": request["id"],
                            "error": {"code": -32600, "message": why}}),
                    };
                    if ws.send(Message::text(reply.to_string())).await.is_err() {
                        // The bridge gave up on this connection (its limit).
                        break;
                    }
                }
            });
        }
    });
}

/// Ends every stand-in this test started, also when it fails.
struct Cleanup(PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::process::Command::new("pkill")
            .args(["-f", &self.0.display().to_string()])
            .status();
    }
}

fn script(path: &Path, text: &str) -> String {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

async fn local(node: &Node) -> Vec<Session> {
    match node
        .rpc(Request::List {
            sender: None,
            project: None,
        })
        .await
    {
        Reply::Sessions { sessions, .. } => sessions,
        other => panic!("{other:?}"),
    }
}

/// The arguments of every client run so far.
fn clients(logs: &Path) -> Vec<Vec<String>> {
    fs::read_to_string(logs.join("clients.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The thread a client run resumes: the word after its flags, before the
/// prompt.
fn resumed_thread(args: &[String]) -> String {
    args.iter()
        .find(|a| Uuid::parse_str(a).is_ok())
        .unwrap_or_else(|| panic!("no thread in {args:?}"))
        .clone()
}

/// Starts `role` as Codex from the page; the client's arguments once it runs.
async fn start(page: &AdminPage, logs: &Path, work: &Path, role: &str) -> (String, Vec<String>) {
    let before = clients(logs).len();
    let started = page
        .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": role}))
        .await;
    let name = started["name"].as_str().unwrap().to_owned();
    let args = eventually(&format!("{name}'s client runs"), async || {
        clients(logs).get(before).cloned()
    })
    .await;
    (name, args)
}

/// A bridge with the stand-in terminal, client and app server, and the
/// roles dev and qa.
struct Bridge {
    node: Node,
    page: AdminPage,
    home: PathBuf,
    logs: PathBuf,
    work: PathBuf,
    codex: &'static Codex,
    _holders: Holders,
    _cleanup: Cleanup,
}

async fn bridge(prefix: &str) -> Bridge {
    let mut node = Node::new(prefix, None);
    let home = node.home.path().to_path_buf();
    let (tools, logs, work) = (
        home.join("tools"),
        home.join("logs"),
        home.join("work").join("mono"),
    );
    let codex_home = home.join(".codex");
    for dir in [&tools, &logs, &work, &codex_home.join("sessions")] {
        fs::create_dir_all(dir).unwrap();
    }
    script(&tools.join("codex-hold"), HOLD);
    node.env.extend([
        (
            "SESSION_BRIDGE_TERMINAL".into(),
            script(&tools.join("terminal"), TERMINAL),
        ),
        (
            "SESSION_BRIDGE_CODEX_BIN".into(),
            script(&tools.join("codex"), CLIENT),
        ),
        ("SB_TEST_LOGS".into(), logs.display().to_string()),
    ]);
    let cleanup = Cleanup(tools.clone());
    let codex: &'static Codex = Box::leak(Box::new(Codex {
        home: codex_home.clone(),
        tools,
        rollouts: Mutex::default(),
        requests: Mutex::default(),
        holders: Mutex::default(),
        slow_start: AtomicBool::new(false),
        fail: Mutex::default(),
    }));
    app_server(
        &session_bridge::codex_wake::control_socket(&codex_home),
        codex,
    );
    node.start().await;
    let page = AdminPage::open(&node).await;
    page.ok(json!({"method": "save_role", "name": "dev", "prompt": "Work as dev."}))
        .await;
    /* REQ-060: Issue #140: QA is a preset, so edit its prompt using the
    current version to keep the launch fixture's custom text. */
    let roles = page.ok(json!({"method": "roles"})).await;
    page.ok(
        json!({"method": "save_role", "name": "qa", "previous": "qa",
        "prompt": "Work as qa.", "version": roles["files"]["qa"]["version"]}),
    )
    .await;
    Bridge {
        node,
        page,
        home,
        logs,
        work,
        codex,
        _holders: Holders(codex),
        _cleanup: cleanup,
    }
}

/* REQ-028: #82 AC-1, AC-2, AC-3 (criteria 6, 7, 8; B-8): a Codex session the
bridge starts on the app server gets its thread at the claim: the app server
creates and names it (cwd, model and effort only), the client resumes that
thread with the first prompt (REQ-041), and the session is listed under the
name the start returned. A start of the same role made while the previous
claim waits for its thread gets the next name (B-1); two roles in one directory get
two threads and two names, each with its role. A root started this way holds root on its very
first request, with no discovery round waited for; a thread with the same
Codex name that the bridge did not bind gets no root. */
#[tokio::test(flavor = "multi_thread")]
async fn a_remote_codex_start_is_named_and_holds_its_role() {
    let mut b = bridge("cr").await;
    let (page, logs, work, codex) = (&b.page, &b.logs, &b.work, b.codex);
    let codex_home = b.home.join(".codex");

    // AC-1: created and named at the claim, resumed by the client. start()
    // returns once the client runs, without waiting for a listing.
    let (dev, args) = start(page, logs, work, "dev").await;
    assert_eq!(dev, "mono-dev-1");
    let thread = resumed_thread(&args);
    assert_eq!(args[0], "resume", "{args:?}");
    assert!(
        args.windows(2).any(|w| w == ["--remote", "unix://"]),
        "{args:?}"
    );
    /* REQ-034: Issue #115: The client gets the new Codex defaults. The
    thread/start request below still leaves approval and sandbox to Codex. */
    assert!(
        args.windows(2)
            .any(|w| w == ["--ask-for-approval", "never"]),
        "{args:?}"
    );
    assert_eq!(args.iter().filter(|w| w.as_str() == "--search").count(), 1);
    assert!(
        !args
            .iter()
            .any(|w| matches!(w.as_str(), "-s" | "--sandbox" | "--yolo")),
        "{args:?}"
    );
    assert!(args.last().unwrap().contains("Work as dev."), "{args:?}");
    let requests = codex.requests.lock().unwrap().clone();
    let methods: Vec<&str> = requests
        .iter()
        .filter_map(|r| r["method"].as_str())
        .collect();
    /* REQ-034, REQ-041: Issue #171: remote resume ignores permission CLI
    flags; apply the selected policy to the owned thread before exec. */
    assert_eq!(
        methods,
        [
            "initialize",
            "thread/start",
            "thread/name/set",
            "initialize",
            "config/read",
            "thread/resume",
            "thread/settings/update"
        ]
    );
    assert_eq!(
        requests[6]["params"],
        json!({"threadId": thread, "approvalPolicy": "never", "approvalsReviewer": "user"})
    );
    let cwd = fs::canonicalize(work).unwrap();
    assert_eq!(requests[1]["params"], json!({"cwd": cwd}));
    assert_eq!(
        requests[2]["params"],
        json!({"threadId": thread, "name": "mono-dev-1"})
    );
    // B-1: a start of the same role made while the previous one's claim
    // waits for its thread (the stand-in holds thread/start back): the
    // claimed name stays taken, so it gets the next number.
    codex.slow_start.store(true, Ordering::SeqCst);
    let before = clients(logs).len();
    let second = page
        .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": "dev"}))
        .await;
    assert_eq!(second["name"], "mono-dev-2", "{second}");
    eventually("mono-dev-2's claim asks for its thread", async || {
        (codex.count("thread/start") == 2).then_some(())
    })
    .await;
    let third = page
        .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": "dev"}))
        .await;
    assert_eq!(third["name"], "mono-dev-3", "{third}");
    let runs = eventually("both clients run", async || {
        let all = clients(logs);
        (all.len() == before + 2).then(|| all[before..].to_vec())
    })
    .await;
    codex.slow_start.store(false, Ordering::SeqCst);
    let mut threads: Vec<String> = runs.iter().map(|a| resumed_thread(a)).collect();
    threads.push(thread.clone());
    threads.sort();
    threads.dedup();
    assert_eq!(threads.len(), 3, "{runs:?}");
    let id = format!("codex:{thread}");
    let listed = eventually("mono-dev-1 listed under its thread", async || {
        local(&b.node)
            .await
            .into_iter()
            .find(|s| s.session_id == id)
    })
    .await;
    assert_eq!(listed.name, "mono-dev-1");
    // AC-3: another role in the same directory: its own thread and name.
    page.ok(json!({"method": "save_spawn_settings", "codex": {
        "approvals": "on-request", "flags": "-c web_search=disabled"
    }}))
    .await;
    let (qa, args) = start(page, logs, work, "qa").await;
    assert_eq!(qa, "mono-qa-1");
    assert!(
        args.windows(2).any(|w| w == ["-a", "on-request"]),
        "{args:?}"
    );
    assert!(
        args.windows(2).any(|w| w == ["-c", "web_search=disabled"]),
        "{args:?}"
    );
    assert!(!args.iter().any(|w| w == "--search"), "{args:?}");
    let third = resumed_thread(&args);
    assert_ne!(third, thread);
    let roles = page.ok(json!({"method": "roles"})).await;
    assert_eq!(roles["assignments"]["mono-dev-1"], "dev", "{roles}");
    assert_eq!(roles["assignments"]["mono-dev-2"], "dev", "{roles}");
    assert_eq!(roles["assignments"]["mono-dev-3"], "dev", "{roles}");
    assert_eq!(roles["assignments"]["mono-qa-1"], "qa", "{roles}");

    /* REQ-028: An unknown caller must not reach launch or role authority. */
    let refused = b
        .node
        .rpc(Request::Spawn {
            sender: Some(format!("codex:{}", Uuid::new_v4())),
            project: None,
            agent: Some(Agent::Codex),
            role: "dev".into(),
            model: None,
            effort: None,
            note: None,
        })
        .await;
    assert!(
        matches!(&refused, Reply::Error { message }
        if message == "The calling session is not live on this laptop"),
        "{refused:?}"
    );

    // AC-2, B-8: root acts on its first request, right after its claim.
    let (root, args) = start(page, logs, work, "root").await;
    assert_eq!(root, "mono-root-1");
    let root_id = format!("codex:{}", resumed_thread(&args));
    let before = clients(logs).len();
    let started = b
        .node
        .rpc(Request::Spawn {
            sender: Some(root_id.clone()),
            project: None,
            agent: Some(Agent::Codex),
            role: "dev".into(),
            model: None,
            effort: None,
            note: None,
        })
        .await;
    assert!(
        matches!(&started, Reply::Spawned { name, .. } if name == "mono-dev-4"),
        "{started:?}"
    );
    let args = eventually("the agent-started client runs", async || {
        clients(logs).get(before).cloned()
    })
    .await;
    /* REQ-028, REQ-034: Issue #171: a validated root child inherits saved
    on-request approvals, while arbitrary saved Run flags stay user-only. */
    let child_thread = resumed_thread(&args);
    assert!(
        codex
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "thread/settings/update"
                && r["params"]
                    == json!({"threadId": child_thread, "approvalPolicy": "on-request", "approvalsReviewer": "user"}))
    );
    let thread_arg = args.iter().position(|arg| arg == &child_thread).unwrap();
    assert_eq!(
        &args[..thread_arg],
        [
            "resume",
            "--remote",
            "unix://",
            "-a",
            "on-request",
            "--search"
        ]
    );
    // A thread with the same Codex name, not made by the bridge: no root.
    let impostor = Uuid::new_v4().to_string();
    let path = codex_home
        .join("sessions")
        .join(format!("rollout-{impostor}.jsonl"));
    live_thread(
        codex,
        &impostor,
        &path,
        cwd.to_str().unwrap(),
        "mono-root-1",
    );
    let impostor_id = format!("codex:{impostor}");
    let refused = b
        .node
        .rpc(Request::Spawn {
            sender: Some(impostor_id),
            project: None,
            agent: Some(Agent::Codex),
            role: "dev".into(),
            model: None,
            effort: None,
            note: None,
        })
        .await;
    match refused {
        Reply::Error { message } => assert!(
            message.contains("Only a session with the root role"),
            "{message}"
        ),
        other => panic!("expected a refusal: {other:?}"),
    }
    b.node.stop().await;
}

/// What the start window of `name` said, once it says anything.
async fn window(logs: &Path, name: &str) -> String {
    let log = logs.join(format!("{name}.log"));
    eventually(&format!("{name}'s window says why"), async || {
        fs::read_to_string(&log).ok().filter(|t| !t.is_empty())
    })
    .await
}

/* REQ-034, REQ-049: Issue #171: restarting applies the newly selected
policy to the same thread before client exec; native refusal runs no client. */
#[tokio::test(flavor = "multi_thread")]
async fn remote_permissions_apply_on_restart_and_refusal_stops_launch() {
    let mut b = bridge("cp").await;
    b.page
        .ok(json!({"method": "save_spawn_settings", "codex": {"approvals": "bypass", "flags": ""}}))
        .await;
    let (_, args) = start(&b.page, &b.logs, &b.work, "dev").await;
    let thread = resumed_thread(&args);
    let id = format!("codex:{thread}");
    assert!(b.codex.requests.lock().unwrap().iter().any(|r|
        r["method"] == "thread/settings/update" && r["params"] == json!({
            "threadId": thread, "approvalPolicy": "never", "sandboxPolicy": {"type": "dangerFullAccess"}, "approvalsReviewer": "user"
        })
    ));
    eventually("the client is restartable", async || {
        let preview = b
            .page
            .ok(json!({"method": "restart_preview", "session_id": id}))
            .await;
        preview["pid"].as_u64().filter(|pid| *pid > 0)
    })
    .await;
    let preview = b
        .page
        .ok(json!({"method": "restart_preview", "session_id": id}))
        .await;
    /* REQ-049: A bypass-to-Ask reset is refused before stopping the client
    because the native API has no configured-default reset operation. */
    let settings_calls = b.codex.count("thread/settings/update");
    b.page
        .ok(json!({"method": "save_spawn_settings", "codex": {"approvals": "ask", "flags": ""}}))
        .await;
    let refused = b
        .page
        .ok(json!({"method": "restart_preview", "session_id": id}))
        .await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("existing client was not stopped"),
        "{refused}"
    );
    assert_eq!(b.codex.count("thread/settings/update"), settings_calls);
    assert_eq!(refused["pid"], preview["pid"]);
    let before_refusal = clients(&b.logs).len();
    let (status, error) = b.page.call(json!({"method": "user_restart", "session_id": id, "pid": preview["pid"], "role": "dev", "flags": "", "resend": false})).await;
    // The local admin RPC carries operation refusals in Reply::Error,
    // with HTTP 200; it does not use HTTP error status for this contract.
    assert_eq!(status, 200, "{error}");
    assert_eq!(error["result"], "error", "{error}");
    assert!(
        error
            .to_string()
            .contains("existing client was not stopped"),
        "{error}"
    );
    assert_eq!(clients(&b.logs).len(), before_refusal);
    assert!(
        session_bridge::spawn::process::command_line(preview["pid"].as_u64().unwrap() as u32)
            .await
            .is_ok()
    );
    b.page.ok(json!({"method": "save_spawn_settings", "codex": {"approvals": "on-request", "flags": "-c sandbox_mode=workspace-write"}})).await;
    let before = clients(&b.logs).len();
    /* REQ-049: A settings change while the new terminal waits must not
    replace the policy checked before the existing client was stopped. */
    fs::write(b.logs.join("hold-launch"), "").unwrap();
    let restarting = b.page.call(json!({"method": "user_restart", "session_id": id, "pid": preview["pid"], "role": "dev", "flags": "", "resend": false}));
    let change_settings = async {
        eventually("the new terminal waits before claim", async || {
            b.logs.join("launch-waiting").exists().then_some(())
        })
        .await;
        b.page.ok(json!({"method": "save_spawn_settings", "codex": {"approvals": "ask", "flags": ""}})).await;
        fs::remove_file(b.logs.join("hold-launch")).unwrap();
    };
    let ((status, restarted_reply), ()) = tokio::join!(restarting, change_settings);
    assert_eq!(status, 200);
    assert_eq!(restarted_reply["result"], "restarting", "{restarted_reply}");
    let restarted = eventually("the same thread restarts", async || {
        clients(&b.logs).get(before).cloned()
    })
    .await;
    assert_eq!(resumed_thread(&restarted), thread);
    assert!(
        b.codex
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "thread/settings/update"
                && r["params"] == json!({"threadId": thread, "approvalPolicy": "on-request", "sandboxPolicy": {"type": "workspaceWrite", "writableRoots": ["/extra-root"], "networkAccess": true}, "approvalsReviewer": "user"}))
    );
    b.page
        .ok(json!({"method": "save_spawn_settings", "codex": {"approvals": "bypass", "flags": ""}}))
        .await;
    *b.codex.fail.lock().unwrap() = Some(Fail::Permissions);
    let before = clients(&b.logs).len();
    let started = b
        .page
        .ok(json!({"method": "spawn", "project": b.work, "agent": "codex", "role": "qa"}))
        .await;
    let said = window(&b.logs, started["name"].as_str().unwrap()).await;
    assert!(
        said.contains("Could not apply the selected Run permissions"),
        "{said}"
    );
    assert!(
        said.contains("selected permissions are disallowed"),
        "{said}"
    );
    assert_eq!(clients(&b.logs).len(), before);
    b.node.stop().await;
}

/* REQ-028: #82 AC-7, OQ-1, OQ-3 (S3c): when the app server cannot give a
remote Codex start its thread (it refuses thread/start, never answers it, or
names the thread without writing its rollout), the start fails with the
reason in its window: no client runs, nothing is bound (no session under the
name, no launch record) and the name is free again, so the next start takes
it. When the bridge cannot record the name after the app server made and
named the thread, the start fails with its own reason; the thread stays,
unbound and without a client (OQ-3), listed under its Codex name, which is
the start's, so that name stays taken and the next start gets the next one. */
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_thread_creation_binds_nothing() {
    let mut b = bridge("cf").await;
    let (page, logs, work, codex) = (&b.page, &b.logs, &b.work, b.codex);
    let not_created = "The Codex app server did not create the session's thread:";
    for (fail, why) in [
        (
            Fail::Refuse,
            "Codex refused thread/start: thread/start is not allowed here",
        ),
        (Fail::Hang, "Codex app server did not answer in time"),
        (Fail::NoRollout, "Codex wrote no rollout for the thread at"),
    ] {
        *codex.fail.lock().unwrap() = Some(fail);
        let before = clients(logs).len();
        let started = page
            .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": "dev"}))
            .await;
        assert_eq!(started["name"], "mono-dev-1", "{fail:?}: {started}");
        let said = window(logs, "mono-dev-1").await;
        assert!(said.contains(not_created), "{fail:?}: {said}");
        assert!(said.contains(why), "{fail:?}: {said}");
        assert!(
            said.contains("Start the session again."),
            "{fail:?}: {said}"
        );
        assert_eq!(clients(logs).len(), before, "{fail:?}: a client ran");
        fs::remove_file(logs.join("mono-dev-1.log")).unwrap();
    }
    // The name was never bound: neither in names.json nor as a record.
    let data = b.node.data();
    let names = fs::read_to_string(data.join("names.json")).unwrap_or_default();
    assert!(!names.contains("mono-dev-1"), "{names}");
    let launches = fs::read_to_string(data.join("launches.json")).unwrap_or_default();
    assert!(!launches.contains("mono-dev-1"), "{launches}");

    // The bridge cannot record the name: names.json cannot be replaced (a
    // folder stands in its place), so the made thread is not bound.
    *codex.fail.lock().unwrap() = None;
    let _ = fs::remove_file(data.join("names.json"));
    fs::create_dir_all(data.join("names.json").join("blocked")).unwrap();
    let before = clients(logs).len();
    let started = page
        .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": "qa"}))
        .await;
    assert_eq!(started["name"], "mono-qa-1", "{started}");
    let said = window(logs, "mono-qa-1").await;
    assert!(
        said.contains("Could not record the session's name; start the session again"),
        "{said}"
    );
    assert_eq!(clients(logs).len(), before, "a client ran");
    fs::remove_dir_all(data.join("names.json")).unwrap();
    fs::remove_file(logs.join("mono-qa-1.log")).unwrap();
    // The thread stays, unbound (OQ-3): listed under its Codex name, with the
    // role the start gave that name (qa, never root), and no client.
    let orphan = codex
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r["method"] == "thread/name/set" && r["params"]["name"] == "mono-qa-1")
        .map(|r| r["params"]["threadId"].as_str().unwrap().to_owned())
        .next_back()
        .unwrap();
    let orphan_id = format!("codex:{orphan}");
    let listed = eventually("the unbound thread listed", async || {
        local(&b.node)
            .await
            .into_iter()
            .find(|s| s.session_id == orphan_id)
    })
    .await;
    assert_eq!(listed.name, "mono-qa-1");
    let roles = page.ok(json!({"method": "roles"})).await;
    assert_eq!(roles["assignments"]["mono-qa-1"], "qa", "{roles}");
    // So its name stays taken: the next qa start gets the next number.
    let (qa, _) = start(page, logs, work, "qa").await;
    assert_eq!(qa, "mono-qa-2");

    // Each app-server failure freed its name: the next good start takes it.
    let (dev, args) = start(page, logs, work, "dev").await;
    assert_eq!(dev, "mono-dev-1");
    let thread = resumed_thread(&args);
    let id = format!("codex:{thread}");
    let listed = eventually("mono-dev-1 listed under its thread", async || {
        local(&b.node)
            .await
            .into_iter()
            .find(|s| s.session_id == id)
    })
    .await;
    assert_eq!(listed.name, "mono-dev-1");
    assert_eq!(codex.count("thread/start"), 6);
    // The unbound thread was never bound, though names.json is written again.
    let names = fs::read_to_string(data.join("names.json")).unwrap();
    assert!(names.contains(&id), "{names}");
    assert!(!names.contains(&orphan), "{names}");
    let records = eventually("mono-dev-1's launch record", async || {
        fs::read_to_string(data.join("launches.json"))
            .ok()
            .filter(|t| t.contains(&id))
    })
    .await;
    assert!(!records.contains(&orphan), "{records}");
    b.node.stop().await;
}

/* REQ-028: #82 AC-4, B-5, OQ-2 (S7): closing a Codex session the bridge
started on the app server ends its own client and takes the session off the
list at once, with no discovery round waited for, though the app server keeps
its thread loaded; it stays off while the thread is discovered. A message to
it is not delivered: the app server is asked for no queue or turn on that
thread, and no `codex queue` runs. A failed Codex read keeps it hidden and
its mark kept, and so does a good scan after it. Once the thread is no
longer discovered, its close mark ends. */
#[tokio::test(flavor = "multi_thread")]
async fn a_closed_remote_session_leaves_the_list_at_once() {
    let mut b = bridge("ch").await;
    let (page, logs, work, codex) = (&b.page, &b.logs, &b.work, b.codex);
    let (dev, args) = start(page, logs, work, "dev").await;
    assert_eq!(dev, "mono-dev-1");
    let thread = resumed_thread(&args);
    let id = format!("codex:{thread}");
    eventually("mono-dev-1 listed", async || {
        local(&b.node)
            .await
            .into_iter()
            .find(|s| s.session_id == id)
    })
    .await;
    let launches = b.node.data().join("launches.json");
    let record = |path: &Path| -> Option<Value> {
        let all: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
        all["sessions"].get(&id).cloned()
    };
    let client = eventually("mono-dev-1's record names its client", async || {
        record(&launches)?["client_pid"].as_u64()
    })
    .await as u32;
    assert!(discovery::is_alive(client));

    let asked = codex.requests.lock().unwrap().len();
    let runs = clients(logs).len();
    let closed = b
        .node
        .rpc(Request::Close {
            sender: None,
            session_id: id.clone(),
        })
        .await;
    assert!(
        matches!(&closed, Reply::Closed { name } if name == "mono-dev-1"),
        "{closed:?}"
    );
    // At once: the very next listing has it no more.
    let listed = local(&b.node).await;
    assert!(!listed.iter().any(|s| s.session_id == id), "{listed:?}");
    eventually("its client ended", async || {
        (!discovery::is_alive(client)).then_some(())
    })
    .await;
    assert!(record(&launches).unwrap()["closed_at"].is_u64());
    // The app server still holds the thread; later rounds keep it off.
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let listed = local(&b.node).await;
        assert!(!listed.iter().any(|s| s.session_id == id), "{listed:?}");
    }
    // A message to it starts nothing on that thread.
    let (_, sent) = page
        .call(json!({"method": "user_send", "session_id": id, "message": "still there?"}))
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let after: Vec<Value> = codex.requests.lock().unwrap()[asked..].to_vec();
    let started: Vec<&Value> = after
        .iter()
        .filter(|r| {
            r["method"] != "initialize"
                && r["method"] != "thread/turns/list"
                && r["method"] != "turn/interrupt"
        })
        .collect();
    assert!(
        started.is_empty(),
        "after the close: {started:?}; send: {sent}"
    );
    let queued: Vec<Vec<String>> = clients(logs)[runs..]
        .iter()
        .filter(|a| a.first().map(String::as_str) == Some("queue"))
        .cloned()
        .collect();
    assert!(queued.is_empty(), "{queued:?}; send: {sent}");

    // A failed Codex read (its state probe cannot list thread-writer-locks)
    // keeps the last round's Codex sessions, which leave the hidden one out:
    // that is no sign the thread is gone, so the mark stays, and a good scan
    // afterwards still keeps it hidden while the stand-in holds the thread.
    let locks = b.home.join(".codex").join("thread-writer-locks");
    fs::create_dir_all(&locks).unwrap();
    fs::set_permissions(&locks, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(fs::read_dir(&locks).is_err(), "the probe must fail");
    for phase in ["failed reads", "good scans"] {
        // Two discovery rounds (3 s apart) each.
        for _ in 0..14 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let listed = local(&b.node).await;
            assert!(
                !listed.iter().any(|s| s.session_id == id),
                "{phase}: {listed:?}"
            );
        }
        assert!(
            record(&launches).unwrap()["closed_at"].is_u64(),
            "{phase} ended the close mark"
        );
        fs::set_permissions(&locks, fs::Permissions::from_mode(0o755)).unwrap();
    }

    // OQ-2: the thread is no longer discovered, so its close mark ends.
    {
        let mut holders = codex.holders.lock().unwrap();
        for mut holder in holders.drain(..) {
            let _ = holder.kill();
            let _ = holder.wait();
        }
    }
    eventually("the close mark ends with the thread", async || {
        record(&launches)
            .filter(|r| r["closed_at"].is_null())
            .map(|_| ())
    })
    .await;
    b.node.stop().await;
}
