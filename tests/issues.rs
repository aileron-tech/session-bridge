//! Issues (REQ-043) end to end: a bridge with its own home, two fake Claude
//! sessions in a real project folder, the control socket, the admin page
//! and the MCP server. Unix only: the sessions are Unix-socket inboxes.
#![cfg(unix)]
use serde_json::{Value, json};
use session_bridge::protocol::{Reply, Request};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    process::{Child, Command},
    time::timeout,
};
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, eventually};

const DEV: &str = "shop-developer-1";
const REVIEWER: &str = "shop-reviewer-1";

struct Setup {
    node: Node,
    folder: PathBuf,
    dev: String,
    reviewer: String,
    /// A session of another project.
    other: String,
    _inboxes: (tempfile::TempDir, Vec<UnixListener>),
    _processes: (Child, Child),
}

/// A record of a live Claude session in `folder`.
fn record(node: &Node, file: &str, pid: u32, name: &str, folder: &Path, socket: &Path) -> String {
    let id = Uuid::new_v4();
    let value = json!({"pid": pid, "sessionId": id, "cwd": folder, "messagingSocketPath": socket,
        "name": name, "status": "idle", "kind": "interactive"});
    fs::write(
        node.home.path().join(".claude/sessions").join(file),
        serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    format!("claude:{id}")
}

/// The developer runs under this test's process id (so an MCP server this
/// test starts speaks for it), the reviewer under a process of its own.
async fn setup() -> Setup {
    let mut node = Node::new("a", None);
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-is-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let bind = |name: &str| {
        let path = dir.join(name);
        let listener = UnixListener::bind(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        (listener, path)
    };
    let ((dev_inbox, dev_path), (reviewer_inbox, reviewer_path), (other_inbox, other_path)) =
        (bind("dev.sock"), bind("rev.sock"), bind("oth.sock"));
    let sleeper = || {
        Command::new("/bin/sleep")
            .arg("300")
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    let (reviewer_process, other_process) = (sleeper(), sleeper());
    let other_folder = node.home.path().join("work/other");
    fs::create_dir_all(&other_folder).unwrap();
    let dev = record(
        &node,
        "dev.json",
        std::process::id(),
        DEV,
        &folder,
        &dev_path,
    );
    let reviewer = record(
        &node,
        "rev.json",
        reviewer_process.id().unwrap(),
        REVIEWER,
        &folder,
        &reviewer_path,
    );
    let other = record(
        &node,
        "oth.json",
        other_process.id().unwrap(),
        "other-dev-1",
        &other_folder,
        &other_path,
    );
    node.start().await;
    for id in [&dev, &reviewer, &other] {
        eventually("the session", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    Setup {
        node,
        folder,
        dev,
        reviewer,
        other,
        _inboxes: (sockets, vec![dev_inbox, reviewer_inbox, other_inbox]),
        _processes: (reviewer_process, other_process),
    }
}

/// Whether `id` is listed as a live session on this laptop.
async fn is_live(node: &Node, id: &str) -> bool {
    match node
        .rpc(Request::List {
            sender: None,
            project: None,
        })
        .await
    {
        Reply::Sessions { sessions, .. } => sessions.iter().any(|s| s.session_id == id),
        _ => false,
    }
}
fn error(reply: Reply) -> String {
    match reply {
        Reply::Error { message } => message,
        other => panic!("expected an error, got {other:?}"),
    }
}
fn shown(reply: Reply) -> Value {
    match reply {
        Reply::IssueShown { issue } => serde_json::to_value(issue).unwrap(),
        other => panic!("expected an issue, got {other:?}"),
    }
}
fn create(sender: &str, title: &str, owner: Option<&str>) -> Request {
    Request::CreateIssue {
        sender: sender.into(),
        title: title.into(),
        criteria: vec!["The cart total is right".into()],
        owner: owner.map(str::to_owned),
        reviewer: None,
        qa_owner: None,
        next_step: String::new(),
        blocker: String::new(),
        waits_for: None,
        requirements: vec!["REQ-043".into()],
        priority: None,
        note: "found in QA".into(),
        kind: None,
        version: None,
        release: None,
    }
}
fn moving(
    sender: &str,
    number: u32,
    to: &str,
    result: Option<&str>,
    evidence: &str,
    commit: &str,
) -> Request {
    Request::MoveIssue {
        sender: sender.into(),
        number,
        to: to.into(),
        note: format!("to {to}"),
        result: result.map(str::to_owned),
        evidence: evidence.into(),
        commit: commit.into(),
    }
}
async fn message_count(node: &Node) -> usize {
    match node.rpc(Request::Status).await {
        Reply::Status { messages, .. } => messages.len(),
        other => panic!("{other:?}"),
    }
}

/* REQ-043: AC-7, AC-8, AC-11..AC-13, AC-16, AC-17: sessions track an
issue through review in their own project, recorded by name; the store is
owner-only in the data folder and nothing is written in the project folder;
owners must be live; another project does not see the issue; the user is
never a session's sender; no message is created; issues survive a
restart and numbering continues. */
#[tokio::test]
async fn sessions_track_issues_in_their_own_project() {
    let mut s = setup().await;
    let before_folder = fs::read_dir(&s.folder).unwrap().count();
    let messages = message_count(&s.node).await;

    let issue = shown(s.node.rpc(create(&s.dev, "Cart total", Some(DEV))).await);
    assert_eq!(issue["number"], 1);
    assert_eq!(issue["state"], "defined");
    assert_eq!(
        issue["history"][0]["who"],
        json!({"kind": "session", "name": DEV})
    );
    assert!(
        error(
            s.node
                .rpc(create(&s.dev, "Ghost owner", Some("shop-qa-9")))
                .await
        )
        .contains("owner")
    );
    let user = format!("user:{}", Uuid::new_v4());
    assert!(
        error(s.node.rpc(create(&user, "As the user", None)).await)
            .contains("the user moves cards")
    );

    for (sender, to, result, evidence) in [
        (&s.dev, "in-progress", None, ""),
        (&s.dev, "review", None, ""),
    ] {
        assert_eq!(
            shown(
                s.node
                    .rpc(moving(sender, 1, to, result, evidence, ""))
                    .await
            )["state"],
            to
        );
    }
    let own = error(
        s.node
            .rpc(moving(&s.dev, 1, "qa", Some("pass"), "read the diff", ""))
            .await,
    );
    assert!(own.ends_with("reviewer must not be the owner"), "{own}");
    let qa = shown(
        s.node
            .rpc(moving(
                &s.reviewer,
                1,
                "qa",
                Some("pass"),
                "read the diff",
                "",
            ))
            .await,
    );
    assert_eq!(qa["state"], "qa");
    assert_eq!(qa["version"], 4);
    assert_eq!(qa["history"][3]["who"]["name"], REVIEWER);

    // Rows and the table, and a ranked search with a snippet.
    let Reply::IssueList { rows, table, .. } = s
        .node
        .rpc(Request::ListIssues {
            sender: s.dev.clone(),
            state: None,
            owner: None,
            blocked: None,
            include_closed: false,
            query: Some("cart".into()),
            limit: None,
            kind: None,
            release: None,
        })
        .await
    else {
        panic!("not a list")
    };
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].snippet.as_deref().unwrap().contains('['),
        "{rows:?}"
    );
    assert!(
        table.starts_with("| issue | state | owner | next step | blocker |"),
        "{table}"
    );

    // Another project's session does not find it (AC-12).
    let missing = error(
        s.node
            .rpc(Request::ShowIssue {
                sender: s.other.clone(),
                number: 1,
            })
            .await,
    );
    assert!(missing.contains("#1 not found"), "{missing}");
    assert_eq!(
        message_count(&s.node).await,
        messages,
        "issue calls create no message"
    );

    // The store (AC-8).
    let id = session_bridge::project_store::project_id(&s.folder).unwrap();
    let dir = s.node.data().join(&id);
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for name in [
        "issues.db",
        "issues.db-wal",
        "issues.db-shm",
        "project.json",
    ] {
        assert_eq!(
            fs::metadata(dir.join(name)).unwrap().permissions().mode() & 0o777,
            0o600,
            "{name}"
        );
    }
    let marker: Value =
        serde_json::from_slice(&fs::read(dir.join("project.json")).unwrap()).unwrap();
    assert_eq!(marker["folder"], s.folder.to_str().unwrap());
    assert_eq!(
        fs::read_dir(&s.folder).unwrap().count(),
        before_folder,
        "nothing in the project folder"
    );

    // A restart keeps everything (AC-7).
    s.node.stop().await;
    s.node.start().await;
    eventually("the developer again", async || {
        is_live(&s.node, &s.dev).await.then_some(())
    })
    .await;
    let again = shown(
        s.node
            .rpc(Request::ShowIssue {
                sender: s.dev.clone(),
                number: 1,
            })
            .await,
    );
    assert_eq!(again, qa);
    assert_eq!(
        shown(s.node.rpc(create(&s.dev, "Second", None)).await)["number"],
        2
    );
    s.node.stop().await;
}

/* REQ-043: AC-19..AC-24, AC-9c, AC-26: the admin page reads the board and
moves a card as the user with its version (a stale one is HTTP 409); the
control socket cannot move as the user; a project whose folder is gone is
listed as missing and read-only. */
#[tokio::test]
async fn the_user_moves_cards_on_the_admin_page() {
    let mut s = setup().await;
    shown(
        s.node
            .rpc(create(
                &s.dev,
                "Checkout <img src=x onerror=alert(1)>",
                Some(DEV),
            ))
            .await,
    );
    shown(s.node.rpc(create(&s.dev, "Closed one", None)).await);
    shown(s.node.rpc(moving(&s.dev, 2, "closed", None, "", "")).await);
    let page = AdminPage::open(&s.node).await;
    let board = page
        .ok(json!({"method": "issues", "project": s.folder}))
        .await;
    assert_eq!(board["result"], "issue_board", "{board}");
    assert_eq!(board["closed_count"], 1);
    assert_eq!(
        board["cards"].as_array().unwrap().len(),
        1,
        "closed cards only on request"
    );
    assert_eq!(
        board["cards"][0]["title"],
        "Checkout <img src=x onerror=alert(1)>"
    );
    assert_eq!(
        board["cards"][0]["allowed_targets"],
        json!(["in-progress", "closed"])
    );
    let listed = board["projects"].as_array().unwrap();
    assert!(
        listed
            .iter()
            .any(|p| p["folder"] == s.folder.to_str().unwrap() && p["missing"] == false),
        "{board}"
    );
    let all = page
        .ok(json!({"method": "issues", "project": s.folder, "include_closed": true}))
        .await;
    assert_eq!(all["cards"].as_array().unwrap().len(), 2);

    let (status, stale) = page
        .call(
            json!({"method": "user_move_issue", "project": s.folder, "number": 1, "version": 0,
            "to": "in-progress", "note": "start"}),
        )
        .await;
    assert_eq!(status, 409, "{stale}");
    let moved = page
        .ok(
            json!({"method": "user_move_issue", "project": s.folder, "number": 1, "version": 1,
            "to": "in-progress", "note": "start"}),
        )
        .await;
    assert_eq!(moved["issue"]["state"], "in-progress", "{moved}");
    assert_eq!(moved["issue"]["history"][1]["who"], json!({"kind": "user"}));
    let (_, refused) = page
        .call(
            json!({"method": "user_move_issue", "project": s.folder, "number": 1, "version": 2,
            "to": "qa", "note": "skip"}),
        )
        .await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("is not allowed"),
        "{refused}"
    );
    let card = page
        .ok(json!({"method": "issue", "project": s.folder, "number": 1}))
        .await;
    assert_eq!(card["issue"]["history"].as_array().unwrap().len(), 2);

    let socket = error(
        s.node
            .rpc(Request::UserMoveIssue {
                project: s.folder.clone(),
                number: 1,
                version: 2,
                to: "review".into(),
                note: "from the socket".into(),
                result: None,
                evidence: String::new(),
                commit: String::new(),
                assign: Default::default(),
            })
            .await,
    );
    assert!(socket.contains("moves cards"), "{socket}");

    // The folder moves away: its issues stay, read-only (AC-9c).
    let moved_to = s.folder.with_file_name("shop-moved");
    fs::rename(&s.folder, &moved_to).unwrap();
    let gone = page
        .ok(json!({"method": "issues", "project": s.folder}))
        .await;
    assert!(
        gone["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["folder"] == s.folder.to_str().unwrap() && p["missing"] == true),
        "{gone}"
    );
    assert_eq!(gone["cards"][0]["allowed_targets"], json!([]));
    let (_, read_only) = page
        .call(
            json!({"method": "user_move_issue", "project": s.folder, "number": 1, "version": 2,
            "to": "review", "note": "ready"}),
        )
        .await;
    assert!(
        read_only["message"].as_str().unwrap().contains("read-only"),
        "{read_only}"
    );
    fs::rename(&moved_to, &s.folder).unwrap();
    let back = page
        .ok(json!({"method": "issues", "project": s.folder}))
        .await;
    assert_eq!(back["cards"][0]["state"], "in-progress");
    s.node.stop().await;
}

/* REQ-043: AC-10, AC-11: the MCP server lists the five issue tools with
descriptions and no sender or who parameter, and a create through it is
recorded with the calling session's name. */
#[tokio::test]
async fn issue_tools_through_mcp() {
    let mut s = setup().await;
    let mut mcp = s.node.cli_command(&["mcp"]);
    let mut mcp = mcp
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"issues-test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"create_issue","arguments":{"title":"From MCP","criteria":["works"]}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"create_issue","arguments":{"title":"x","sender":"user"}}}),
    ];
    for request in requests {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }
    let mut answers = std::collections::BTreeMap::new();
    while answers.len() < 4 {
        let line = timeout(Duration::from_secs(10), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        if let Some(id) = response["id"].as_u64() {
            answers.insert(id, response);
        }
    }
    let tools = answers[&2]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for name in [
        "create_issue",
        "update_issue",
        "move_issue",
        "list_issues",
        "show_issue",
    ] {
        let tool = tools
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {names:?}"));
        let description = tool["description"].as_str().unwrap();
        assert!(description.contains("never user approval"), "{name}");
        let properties = tool["inputSchema"]["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        assert!(
            !properties.contains_key("sender") && !properties.contains_key("who"),
            "{name}"
        );
    }
    // The issue tools among all 14 (REQ-044 adds five requirement tools).
    assert_eq!(tools.len(), 14, "{names:?}");
    let text = answers[&3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let created: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        created["issue"]["history"][0]["who"]["name"], DEV,
        "{created}"
    );
    assert!(
        answers[&4].get("error").is_some() || answers[&4]["result"]["isError"] == true,
        "{}",
        answers[&4]
    );
    drop(input);
    let _ = timeout(Duration::from_secs(5), mcp.wait()).await;
    s.node.stop().await;
}
