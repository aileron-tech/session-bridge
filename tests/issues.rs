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
    /* REQ-060: Issue #144: Edit the provisioned roles with their current
    file versions before assigning live sessions. */
    let page = AdminPage::open(&node).await;
    let roles = page.ok(json!({"method":"roles"})).await;
    for role in ["project-manager", "developer"] {
        let version = roles["files"][role]["version"]
            .as_str()
            .expect("preset role has a file version");
        page.ok(json!({"method":"save_role","name":role,"previous":role,
            "prompt":"Exercise issue assignments.","version":version}))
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
/* REQ-060: generic issue fixtures retain declared developer phases for
authorship, with other phases ruleless, a PM and a real planning release. */
async fn prepare_assignments(s: &Setup, make_release: bool) {
    let page = AdminPage::open(&s.node).await;
    let mut workflow = session_bridge::workflow::default_workflow();
    for state in &mut workflow.states {
        if !matches!(state.id.as_str(), "in-progress" | "fix") {
            state.rules.clear();
        }
    }
    page.ok(
        json!({"method":"user_save_workflow","project":s.folder,"version":0,"workflow":workflow}),
    )
    .await;
    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"project-manager"}))
        .await;
    if make_release {
        page.ok(json!({"method":"user_create_release","project":s.folder,
            "version":"1.0.0","title":"Current work","note":"Plan"}))
            .await;
    }
}
async fn assign_current(s: &Setup, number: u32, target: &str) {
    let request = serde_json::from_value(json!({"method":"update_issue","sender":s.dev,
        "number":number,"assigned":target,"note":"Assign phase"}))
    .unwrap();
    shown(s.node.rpc(request).await);
}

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
/* REQ-060: issue request fixtures use the single current assigned field. */
fn create(sender: &str, title: &str, owner: Option<&str>) -> Request {
    Request::CreateIssue {
        sender: sender.into(),
        title: title.into(),
        criteria: vec!["The cart total is right".into()],
        assigned: owner.map(str::to_owned),
        next_step: String::new(),
        blocker: String::new(),
        waits_for: None,
        requirements: vec!["REQ-043".into()],
        priority: None,
        note: "found in QA".into(),
        kind: None,
        version: None,
        release: owner.map(|_| "1.0.0".into()),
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

/* REQ-060: AC-7, AC-8, AC-11..AC-13, AC-16, AC-17: sessions track an
issue through review in their own project, recorded by name; the store is
owner-only in the data folder and nothing is written in the project folder;
owners must be live; another project does not see the issue; the user is
never a session's sender; no message is created; issues survive a
restart and numbering continues. */
#[tokio::test]
async fn sessions_track_issues_in_their_own_project() {
    let mut s = setup().await;
    prepare_assignments(&s, true).await;
    let before_folder = fs::read_dir(&s.folder).unwrap().count();
    let page = AdminPage::open(&s.node).await;

    let issue = shown(s.node.rpc(create(&s.dev, "Cart total", Some(DEV))).await);
    assert_eq!(issue["number"], 2);
    assert_eq!(issue["state"], "defined");
    assert_eq!(
        issue["history"][0]["who"],
        json!({"kind": "session", "name": s.dev})
    );
    assert!(
        error(
            s.node
                .rpc(create(&s.dev, "Ghost owner", Some("shop-qa-9")))
                .await
        )
        .contains("assigned")
    );
    let user = format!("user:{}", Uuid::new_v4());
    assert!(
        error(s.node.rpc(create(&user, "As the user", None)).await)
            .contains("the user moves cards")
    );

    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"developer"}))
        .await;
    let before_moves = message_count(&s.node).await;
    for (sender, to, result, evidence) in [
        (&s.dev, "in-progress", None, ""),
        (&s.dev, "review", None, ""),
    ] {
        assert_eq!(
            shown(
                s.node
                    .rpc(moving(sender, 2, to, result, evidence, ""))
                    .await
            )["state"],
            to
        );
    }
    let own = error(
        s.node
            .rpc(moving(&s.dev, 2, "qa", Some("pass"), "read the diff", ""))
            .await,
    );
    assert!(own.ends_with("reviewer must not be the owner"), "{own}");
    assert_eq!(
        message_count(&s.node).await,
        before_moves,
        "phase calls send nothing without a plan"
    );
    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"project-manager"}))
        .await;
    assign_current(&s, 2, &s.reviewer).await;
    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"developer"}))
        .await;
    let messages = message_count(&s.node).await;
    let qa = shown(
        s.node
            .rpc(moving(
                &s.reviewer,
                2,
                "qa",
                Some("pass"),
                "read the diff",
                "",
            ))
            .await,
    );
    assert_eq!(qa["state"], "qa");
    assert_eq!(qa["version"], 5);
    assert_eq!(qa["history"][4]["who"]["name"], s.reviewer);

    // Rows and the table, and a ranked search with a snippet.
    let Reply::IssueList { rows, table, .. } = s
        .node
        .rpc(Request::ListIssues {
            sender: s.dev.clone(),
            state: None,
            assigned: None,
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
        table.starts_with("| issue | state | assigned | next step | blocker |"),
        "{table}"
    );

    // Another project's session does not find it (AC-12).
    let missing = error(
        s.node
            .rpc(Request::ShowIssue {
                sender: s.other.clone(),
                number: 2,
            })
            .await,
    );
    assert!(missing.contains("#2 not found"), "{missing}");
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
                number: 2,
            })
            .await,
    );
    assert_eq!(again, qa);
    assert_eq!(
        shown(s.node.rpc(create(&s.dev, "Second", None)).await)["number"],
        3
    );
    s.node.stop().await;
}

/* REQ-060: AC-19..AC-24, AC-9c, AC-26: the admin page reads the board and
moves a card as the user with its version (a stale one is HTTP 409); the
control socket cannot move as the user; a project whose folder is gone is
listed as missing and read-only. */
#[tokio::test]
async fn the_user_moves_cards_on_the_admin_page() {
    let mut s = setup().await;
    prepare_assignments(&s, true).await;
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
    shown(s.node.rpc(moving(&s.dev, 3, "closed", None, "", "")).await);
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
            json!({"method": "user_move_issue", "project": s.folder, "number": 2, "version": 0,
            "to": "in-progress", "note": "start"}),
        )
        .await;
    assert_eq!(status, 409, "{stale}");
    let moved = page
        .ok(
            json!({"method": "user_move_issue", "project": s.folder, "number": 2, "version": 1,
            "to": "in-progress", "note": "start"}),
        )
        .await;
    assert_eq!(moved["issue"]["state"], "in-progress", "{moved}");
    assert_eq!(moved["issue"]["history"][1]["who"], json!({"kind": "user"}));
    let (_, refused) = page
        .call(
            json!({"method": "user_move_issue", "project": s.folder, "number": 2, "version": 2,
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
        .ok(json!({"method": "issue", "project": s.folder, "number": 2}))
        .await;
    assert_eq!(card["issue"]["history"].as_array().unwrap().len(), 2);

    let socket = error(
        s.node
            .rpc(Request::UserMoveIssue {
                project: s.folder.clone(),
                number: 2,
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
            json!({"method": "user_move_issue", "project": s.folder, "number": 2, "version": 2,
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

/* REQ-060: A-1 AC-34..AC-37, D-A1, D-A3: the admin page reads the List
through issue_rows: every issue, closed ones included; a search ranked with
snippets and refused as `list_issues` refuses it; filters that combine; a
column sort; the issue reply names its requirements for the cross-reference.
The control socket cannot read the List. */
#[tokio::test]
async fn the_admin_page_lists_and_searches_issue_rows() {
    let mut s = setup().await;
    prepare_assignments(&s, true).await;
    shown(
        s.node
            .rpc(create(&s.dev, "Cart total is wrong", Some(DEV)))
            .await,
    );
    shown(s.node.rpc(create(&s.dev, "Checkout button", None)).await);
    shown(s.node.rpc(moving(&s.dev, 3, "closed", None, "", "")).await);
    let page = AdminPage::open(&s.node).await;
    let rows = |reply: &Value| -> Vec<u64> {
        reply["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["number"].as_u64().unwrap())
            .collect()
    };
    let all = page
        .ok(json!({"method": "issue_rows", "project": s.folder}))
        .await;
    assert_eq!(all["result"], "issue_rows", "{all}");
    assert_eq!(rows(&all), [3, 2], "closed ones are rows too, newest first");
    assert_eq!(
        (
            all["total"].clone(),
            all["page"].clone(),
            all["pages"].clone()
        ),
        (json!(2), json!(0), json!(1))
    );
    assert_eq!(all["rows"][1]["assigned"], s.dev);
    assert_eq!(all["rows"][1]["requirement_labels"], json!(["REQ-043"]));
    assert!(all["rows"][1]["updated"].as_u64().unwrap() > 0, "{all}");
    assert_eq!(all["rows"][1]["release"], "1.0.0");

    let found = page
        .ok(json!({"method": "issue_rows", "project": s.folder, "query": "wrong"}))
        .await;
    assert_eq!(rows(&found), [2], "{found}");
    assert!(
        found["rows"][0]["snippet"]
            .as_str()
            .unwrap()
            .contains("[wrong]"),
        "{found}"
    );
    let blank = page
        .ok(json!({"method": "issue_rows", "project": s.folder, "query": "  "}))
        .await;
    assert_eq!(rows(&blank), [3, 2], "an empty box lists every issue");
    let many = vec!["word"; 33].join(" ");
    for (request, refusal) in [
        (
            json!({"method": "issue_rows", "project": s.folder, "query": many}),
            "at most 32 words",
        ),
        (
            json!({"method": "issue_rows", "project": s.folder, "query": "\"*\" OR"}),
            "",
        ),
        (
            json!({"method": "issue_rows", "project": s.folder, "requirement": "cart"}),
            "REQ-<3 or more digits>",
        ),
        (
            json!({"method": "issue_rows", "project": s.folder, "state": ["nowhere"]}),
            "nowhere",
        ),
    ] {
        // A refusal is an error reply (HTTP 200, as every refused call).
        let (status, reply) = page.call(request.clone()).await;
        assert_eq!(status, 200, "{request} {reply}");
        if refusal.is_empty() {
            // Operators are searched as words, as in list_issues (AC-30).
            assert_eq!(reply["result"], "issue_rows", "{request} {reply}");
        } else {
            assert_eq!(reply["result"], "error", "{request} {reply}");
            assert!(
                reply["message"].as_str().unwrap().contains(refusal),
                "{request} {reply}"
            );
        }
    }

    for (filter, expected) in [
        (json!({"state": ["closed"]}), vec![3]),
        (json!({"assigned": "-"}), vec![3]),
        (json!({"assigned": s.dev}), vec![2]),
        (
            json!({"requirement": "REQ-043", "state": ["defined", "closed"]}),
            vec![3, 2],
        ),
        (json!({"assigned": s.dev, "query": "checkout"}), vec![]),
        (json!({"release": "-"}), vec![3]),
        (json!({"sort": {"col": "title", "dir": "desc"}}), vec![3, 2]),
        (
            json!({"sort": {"col": "assigned", "dir": "desc"}}),
            vec![2, 3],
        ),
    ] {
        let mut request = json!({"method": "issue_rows", "project": s.folder});
        request
            .as_object_mut()
            .unwrap()
            .extend(filter.as_object().unwrap().clone());
        let reply = page.ok(request.clone()).await;
        assert_eq!(rows(&reply), expected, "{request} {reply}");
    }

    let card = page
        .ok(json!({"method": "issue", "project": s.folder, "number": 2}))
        .await;
    assert_eq!(
        card["issue"]["requirement_links"],
        json!([{"id": "REQ-043", "label": "REQ-043"}]),
        "a requirement the project does not hold has no status: {card}"
    );
    let socket = error(
        s.node
            .rpc(Request::IssueRows {
                project: s.folder.clone(),
                query: None,
                state: Vec::new(),
                assigned: None,
                requirement: None,
                release: None,
                sort: None,
                page: 0,
            })
            .await,
    );
    assert!(socket.contains("Only the admin page"), "{socket}");
    s.node.stop().await;
}

/* REQ-060: A-1 AC-38: a refused requirements store (a damaged
requirements.db) keeps the issue's card readable: the admin page's issue
call answers with the linked ids, bare, without status or text, and does
not fail. */
#[tokio::test]
async fn a_refused_requirements_store_keeps_the_card_with_bare_links() {
    let mut s = setup().await;
    prepare_assignments(&s, true).await;
    shown(
        s.node
            .rpc(create(&s.dev, "Cart total is wrong", Some(DEV)))
            .await,
    );
    let id = session_bridge::project_store::project_id(&s.folder).unwrap();
    let file = s.node.data().join(id).join("requirements.db");
    fs::write(&file, b"not a database. ".repeat(256)).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    let page = AdminPage::open(&s.node).await;
    let card = page
        .ok(json!({"method": "issue", "project": s.folder, "number": 2}))
        .await;
    assert_eq!(card["issue"]["number"], 2, "{card}");
    assert_eq!(
        card["issue"]["requirement_links"],
        json!([{"id": "REQ-043", "label": "REQ-043"}]),
        "{card}"
    );
    s.node.stop().await;
}

/* REQ-060: A-1 AC-34, AC-36, AC-37, AC-40: with REQ-052's release cards, a
List row shows the version of the release its issue is linked to, the card
itself is not a row, and the release filter and column use that version. */
#[tokio::test]
async fn issue_rows_show_the_release_an_issue_is_linked_to() {
    let mut s = setup().await;
    prepare_assignments(&s, false).await;
    let page = AdminPage::open(&s.node).await;
    shown(s.node.rpc(create(&s.dev, "In no release", None)).await);
    let card = page
        .ok(json!({"method": "user_create_release", "project": s.folder,
            "version": "0.7.0", "title": "Release 0.7.0"}))
        .await;
    assert_eq!(card["issue"]["number"], 2, "{card}");
    let linked = shown(
        s.node
            .rpc(release_issue(&s.dev, "Cart total", "0.7.0"))
            .await,
    );
    assert_eq!(linked["number"], 3, "{linked}");
    let rows = |reply: &Value| -> Vec<(u64, Value)> {
        reply["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["number"].as_u64().unwrap(), r["release"].clone()))
            .collect()
    };
    let all = page
        .ok(json!({"method": "issue_rows", "project": s.folder}))
        .await;
    assert_eq!(
        rows(&all),
        [(3, json!("0.7.0")), (1, Value::Null)],
        "the release card is not a row: {all}"
    );
    assert_eq!(all["total"], 2, "{all}");
    for (filter, expected) in [
        (json!({"release": "0.7.0"}), vec![(3, json!("0.7.0"))]),
        (json!({"release": "-"}), vec![(1, Value::Null)]),
        (json!({"release": "0.8.0"}), vec![]),
        (
            json!({"release": "0.7.0", "query": "cart"}),
            vec![(3, json!("0.7.0"))],
        ),
        (
            json!({"sort": {"col": "release", "dir": "desc"}}),
            vec![(3, json!("0.7.0")), (1, Value::Null)],
        ),
    ] {
        let mut request = json!({"method": "issue_rows", "project": s.folder});
        request
            .as_object_mut()
            .unwrap()
            .extend(filter.as_object().unwrap().clone());
        let reply = page.ok(request.clone()).await;
        assert_eq!(rows(&reply), expected, "{request} {reply}");
    }
    s.node.stop().await;
}

/* REQ-060: AC-10, AC-11: the MCP server lists the five issue tools with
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
    // The issue tools among all 15 (REQ-044 adds five requirement tools;
    // REQ-020 A-1 D-11 adds read_channel).
    assert_eq!(tools.len(), 15, "{names:?}");
    let text = answers[&3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let created: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        created["issue"]["history"][0]["who"]["name"], s.dev,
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

fn release_issue(sender: &str, title: &str, release: &str) -> Request {
    let Request::CreateIssue {
        sender,
        title,
        criteria,
        assigned,
        next_step,
        blocker,
        waits_for,
        requirements,
        priority,
        note,
        ..
    } = create(sender, title, Some(DEV))
    else {
        unreachable!()
    };
    Request::CreateIssue {
        sender,
        title,
        criteria,
        assigned,
        next_step,
        blocker,
        waits_for,
        requirements,
        priority,
        note,
        kind: None,
        version: None,
        release: Some(release.into()),
    }
}
fn list(sender: &str, kind: Option<&str>, release: Option<&str>) -> Request {
    Request::ListIssues {
        sender: sender.into(),
        state: None,
        assigned: None,
        blocked: None,
        include_closed: false,
        query: None,
        limit: None,
        kind: kind.map(str::to_owned),
        release: release.map(str::to_owned),
    }
}
fn listed(reply: Reply) -> (Vec<u32>, Value) {
    match reply {
        Reply::IssueList { rows, releases, .. } => (
            rows.iter().map(|r| r.number).collect(),
            serde_json::to_value(releases).unwrap(),
        ),
        other => panic!("not a list: {other:?}"),
    }
}

/* REQ-052: AC-13, AC-10, AC-7, AC-15 (data): the user creates a release on
the admin page (the control socket cannot, and a session without the
manager role is refused); sessions link issues with create_issue and read
them with list_issues (kind and release filters, releases listed apart with
their progress) and show_issue (linked issues, readiness, blockers); a
project-manager session freezes and publishes it, moving its ready issue
into the release state; the board shows the band and each card's release;
nothing is sent. */
#[tokio::test]
async fn releases_through_the_issue_tools() {
    let mut s = setup().await;
    let page = AdminPage::open(&s.node).await;
    shown(s.node.rpc(create(&s.dev, "An ordinary issue", None)).await);
    let refused = error(
        s.node
            .rpc(Request::CreateIssue {
                sender: s.dev.clone(),
                title: "Release 0.9".into(),
                criteria: Vec::new(),
                assigned: None,
                next_step: String::new(),
                blocker: String::new(),
                waits_for: None,
                requirements: Vec::new(),
                priority: None,
                note: String::new(),
                kind: Some("release".into()),
                version: Some("0.9".into()),
                release: None,
            })
            .await,
    );
    assert!(refused.contains("needs a release manager"), "{refused}");
    let socket = error(
        s.node
            .rpc(Request::UserCreateRelease {
                project: s.folder.clone(),
                version: "1.0".into(),
                title: "Release 1.0".into(),
                criteria: Vec::new(),
                note: String::new(),
            })
            .await,
    );
    assert!(socket.contains("admin page"), "{socket}");
    let created = page
        .ok(json!({"method": "user_create_release", "project": s.folder,
            "version": "1.0", "title": "Release <b>1.0</b>", "note": "planned"}))
        .await;
    assert_eq!(created["issue"]["kind"], "release");
    assert_eq!(created["issue"]["state"], "planning");
    assert_eq!(created["issue"]["release_version"], "1.0");
    let release = created["issue"]["number"].as_u64().unwrap();
    assert_eq!(release, 2);

    prepare_assignments(&s, false).await;
    // Linked at creation; listed apart, by kind and by release.
    let linked = shown(s.node.rpc(release_issue(&s.dev, "Cart total", "1.0")).await);
    assert_eq!(linked["release"], "1.0");
    let (rows, releases) = listed(s.node.rpc(list(&s.dev, None, None)).await);
    assert_eq!(rows, [1, 3]);
    assert_eq!(releases[0]["version"], "1.0");
    assert_eq!(
        (releases[0]["linked"].clone(), releases[0]["ready"].clone()),
        (json!(1), json!(0))
    );
    assert_eq!(
        listed(s.node.rpc(list(&s.dev, Some("release"), None)).await).0,
        [2]
    );
    assert_eq!(
        listed(s.node.rpc(list(&s.dev, None, Some("1.0"))).await).0,
        [3]
    );
    let status = shown(
        s.node
            .rpc(Request::ShowIssue {
                sender: s.dev.clone(),
                number: 2,
            })
            .await,
    );
    assert_eq!(status["release_status"]["linked"][0]["number"], 3);
    assert_eq!(
        status["release_status"]["blockers"],
        json!(["#3 (defined): not ready"])
    );
    assert_eq!(status["allowed_targets"], json!(["frozen", "closed"]));

    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"developer"}))
        .await;
    // Walk #3 to qa: the developer starts it, the reviewer passes it.
    shown(
        s.node
            .rpc(moving(&s.dev, 3, "in-progress", None, "", ""))
            .await,
    );
    shown(s.node.rpc(moving(&s.dev, 3, "review", None, "", "")).await);
    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"project-manager"}))
        .await;
    assign_current(&s, 3, &s.reviewer).await;
    page.ok(json!({"method":"assign_role","session_id":s.dev,"role":"developer"}))
        .await;
    let start = message_count(&s.node).await;
    shown(
        s.node
            .rpc(moving(&s.reviewer, 3, "qa", Some("pass"), "read it", ""))
            .await,
    );
    // A session without the role cannot freeze; a project-manager can.
    let not_pm = error(s.node.rpc(moving(&s.dev, 2, "frozen", None, "", "")).await);
    assert!(not_pm.contains("needs a release manager"), "{not_pm}");
    assert_eq!(
        message_count(&s.node).await,
        start,
        "issue calls send nothing"
    );
    page.ok(json!({"method": "assign_role", "session_id": s.reviewer, "role": "project-manager"}))
        .await;
    // Assigning the role sends its assignment message; the release calls
    // after it send nothing.
    let before = message_count(&s.node).await;
    shown(
        s.node
            .rpc(moving(&s.reviewer, 2, "frozen", None, "", ""))
            .await,
    );
    let board = page
        .ok(json!({"method": "issues", "project": s.folder}))
        .await;
    assert_eq!(board["releases"][0]["state"], "frozen");
    assert_eq!(board["releases"][0]["title"], "Release <b>1.0</b>");
    let cards: Vec<(Value, Value)> = board["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["number"].clone(), c["release"].clone()))
        .collect();
    assert_eq!(cards, [(json!(1), Value::Null), (json!(3), json!("1.0"))]);
    let only = page
        .ok(json!({"method": "issues", "project": s.folder, "release": "1.0"}))
        .await;
    assert_eq!(only["cards"].as_array().unwrap().len(), 1);

    // Publish: #3 moves with the release.
    let published = shown(
        s.node
            .rpc(moving(
                &s.reviewer,
                2,
                "released",
                Some("pass"),
                "suite green",
                "abc123",
            ))
            .await,
    );
    assert_eq!(published["state"], "released");
    assert_eq!(published["release_status"]["released"], 1);
    let shipped = shown(
        s.node
            .rpc(Request::ShowIssue {
                sender: s.dev.clone(),
                number: 3,
            })
            .await,
    );
    assert_eq!(shipped["state"], "released");
    let entry = shipped["history"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(
        (entry["note"].clone(), entry["commit"].clone()),
        (json!("released with #2 1.0"), json!("abc123"))
    );
    assert_eq!(message_count(&s.node).await, before, "nothing is sent");
    s.node.stop().await;
}
