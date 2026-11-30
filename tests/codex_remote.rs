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
    discovery::Session,
    protocol::{Reply, Request},
    spawn::Agent,
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tokio::net::UnixListener;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, eventually};

const TERMINAL: &str = "#!/bin/sh\n# Stand-in terminal: <title> <command...>, run in the background.\ntitle=$1; shift\n\"$@\" >\"$SB_TEST_LOGS/$title.log\" 2>&1 </dev/null &\n";

/// Stand-in Codex client: records its arguments, one JSON array per run,
/// then waits like a terminal client. It holds no rollout: the app server
/// does.
const CLIENT: &str = r#"#!/usr/bin/env python3
import json, os, sys, time
with open(os.path.join(os.environ["SB_TEST_LOGS"], "clients.jsonl"), "a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
while True:
    time.sleep(1)
"#;

/// Holds its first argument open until killed, as Codex holds a rollout;
/// touches its second argument once the file is held.
const HOLD: &str = "#!/bin/sh\nexec 3<\"$1\"\n: > \"$2\"\nwhile :; do sleep 1 3<&-; done\n";

/// The stand-in app server's state: where it keeps threads, and the rollout
/// path it reported per thread.
struct Codex {
    home: PathBuf,
    tools: PathBuf,
    rollouts: Mutex<std::collections::BTreeMap<String, (PathBuf, String)>>,
    requests: Mutex<Vec<Value>>,
    /// The `codex-hold` processes, ended and reaped by [`Holders`].
    holders: Mutex<Vec<std::process::Child>>,
}

/// Ends and reaps every `codex-hold` process at the test's end, also when it
/// fails.
struct Holders;
impl Drop for Holders {
    fn drop(&mut self) {
        let Some(codex) = CODEX.get() else { return };
        let mut holders = codex.holders.lock().unwrap_or_else(|e| e.into_inner());
        for mut holder in holders.drain(..) {
            let _ = holder.kill();
            let _ = holder.wait();
        }
    }
}
static CODEX: OnceLock<Codex> = OnceLock::new();
/// While set, the stand-in answers thread/start only after 1 s, so a test
/// can act while a claim waits for its thread.
static SLOW_START: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
/// rollout; everything else is agreed to.
fn answer(request: &Value) -> Value {
    let codex = CODEX.get().unwrap();
    codex.requests.lock().unwrap().push(request.clone());
    match request["method"].as_str() {
        Some("thread/start") => {
            if SLOW_START.load(std::sync::atomic::Ordering::SeqCst) {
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
            json!({"thread": {"id": id, "path": path, "name": null}})
        }
        Some("thread/name/set") => {
            let id = request["params"]["threadId"].as_str().unwrap();
            let name = request["params"]["name"].as_str().unwrap();
            let (path, cwd) = codex.rollouts.lock().unwrap()[id].clone();
            live_thread(codex, id, &path, &cwd, name);
            json!({})
        }
        _ => json!({}),
    }
}

fn app_server(socket: &Path) {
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
                    let result = tokio::task::block_in_place(|| answer(&request));
                    let reply = json!({"id": request["id"], "result": result});
                    ws.send(Message::text(reply.to_string())).await.unwrap();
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
    let mut node = Node::new("cr", None);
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
    let _cleanup = Cleanup(tools.clone());
    let _holders = Holders;
    assert!(
        CODEX
            .set(Codex {
                home: codex_home.clone(),
                tools: tools.clone(),
                rollouts: Mutex::default(),
                requests: Mutex::default(),
                holders: Mutex::default(),
            })
            .is_ok()
    );
    app_server(&session_bridge::codex_wake::control_socket(&codex_home));
    node.start().await;
    let page = AdminPage::open(&node).await;
    for role in ["dev", "qa"] {
        page.ok(json!({"method": "save_role", "name": role, "prompt": format!("Work as {role}.")}))
            .await;
    }

    // AC-1: created and named at the claim, resumed by the client. start()
    // returns once the client runs, without waiting for a listing.
    let (dev, args) = start(&page, &logs, &work, "dev").await;
    assert_eq!(dev, "mono-dev-1");
    let thread = resumed_thread(&args);
    assert_eq!(args[0], "resume", "{args:?}");
    assert!(
        args.windows(2).any(|w| w == ["--remote", "unix://"]),
        "{args:?}"
    );
    assert!(args.last().unwrap().contains("Work as dev."), "{args:?}");
    let requests = CODEX.get().unwrap().requests.lock().unwrap().clone();
    let methods: Vec<&str> = requests
        .iter()
        .filter_map(|r| r["method"].as_str())
        .collect();
    assert_eq!(methods, ["initialize", "thread/start", "thread/name/set"]);
    let cwd = fs::canonicalize(&work).unwrap();
    assert_eq!(requests[1]["params"], json!({"cwd": cwd}));
    assert_eq!(
        requests[2]["params"],
        json!({"threadId": thread, "name": "mono-dev-1"})
    );
    // B-1: a start of the same role made while the previous one's claim
    // waits for its thread (the stand-in holds thread/start back): the
    // claimed name stays taken, so it gets the next number.
    SLOW_START.store(true, std::sync::atomic::Ordering::SeqCst);
    let before = clients(&logs).len();
    let second = page
        .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": "dev"}))
        .await;
    assert_eq!(second["name"], "mono-dev-2", "{second}");
    let thread_starts = || {
        CODEX
            .get()
            .unwrap()
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == "thread/start")
            .count()
    };
    eventually("mono-dev-2's claim asks for its thread", async || {
        (thread_starts() == 2).then_some(())
    })
    .await;
    let third = page
        .ok(json!({"method": "spawn", "project": work, "agent": "codex", "role": "dev"}))
        .await;
    assert_eq!(third["name"], "mono-dev-3", "{third}");
    let runs = eventually("both clients run", async || {
        let all = clients(&logs);
        (all.len() == before + 2).then(|| all[before..].to_vec())
    })
    .await;
    SLOW_START.store(false, std::sync::atomic::Ordering::SeqCst);
    let mut threads: Vec<String> = runs.iter().map(|a| resumed_thread(a)).collect();
    threads.push(thread.clone());
    threads.sort();
    threads.dedup();
    assert_eq!(threads.len(), 3, "{runs:?}");
    let id = format!("codex:{thread}");
    let listed = eventually("mono-dev-1 listed under its thread", async || {
        local(&node).await.into_iter().find(|s| s.session_id == id)
    })
    .await;
    assert_eq!(listed.name, "mono-dev-1");
    // AC-3: another role in the same directory: its own thread and name.
    let (qa, args) = start(&page, &logs, &work, "qa").await;
    assert_eq!(qa, "mono-qa-1");
    let third = resumed_thread(&args);
    assert_ne!(third, thread);
    let roles = page.ok(json!({"method": "roles"})).await;
    assert_eq!(roles["assignments"]["mono-dev-1"], "dev", "{roles}");
    assert_eq!(roles["assignments"]["mono-dev-2"], "dev", "{roles}");
    assert_eq!(roles["assignments"]["mono-dev-3"], "dev", "{roles}");
    assert_eq!(roles["assignments"]["mono-qa-1"], "qa", "{roles}");

    // AC-2, B-8: root acts on its first request, right after its claim.
    let (root, args) = start(&page, &logs, &work, "root").await;
    assert_eq!(root, "mono-root-1");
    let root_id = format!("codex:{}", resumed_thread(&args));
    let started = node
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
    // A thread with the same Codex name, not made by the bridge: no root.
    let impostor = Uuid::new_v4().to_string();
    let path = codex_home
        .join("sessions")
        .join(format!("rollout-{impostor}.jsonl"));
    live_thread(
        CODEX.get().unwrap(),
        &impostor,
        &path,
        cwd.to_str().unwrap(),
        "mono-root-1",
    );
    let impostor_id = format!("codex:{impostor}");
    let refused = node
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
    node.stop().await;
}
