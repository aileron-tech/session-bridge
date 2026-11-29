//! Requirements (REQ-044) end to end: a bridge with its own home, fake
//! Claude sessions in a real project folder, the control socket and the
//! admin page. Unix only: the sessions are Unix-socket inboxes.
#![cfg(unix)]
use serde_json::{Value, json};
use session_bridge::protocol::{Reply, Request};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};
use tokio::{net::UnixListener, process::Command};
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, eventually};

const WRITER: &str = "shop-requirements-1";
const READER: &str = "shop-developer-1";

struct Setup {
    node: Node,
    folder: PathBuf,
    writer: String,
    reader: String,
    /// A session of another project.
    other: String,
    _inboxes: (tempfile::TempDir, Vec<UnixListener>),
    _processes: Vec<tokio::process::Child>,
}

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

async fn setup() -> Setup {
    let mut node = Node::new("a", None);
    let folder = node.home.path().join("work/shop");
    let other_folder = node.home.path().join("work/other");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(&other_folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-rq-")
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
    let (w, r, o) = (bind("w.sock"), bind("r.sock"), bind("o.sock"));
    let sleeper = || {
        Command::new("/bin/sleep")
            .arg("300")
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    let processes = vec![sleeper(), sleeper(), sleeper()];
    let writer = record(
        &node,
        "w.json",
        processes[0].id().unwrap(),
        WRITER,
        &folder,
        &w.1,
    );
    let reader = record(
        &node,
        "r.json",
        processes[1].id().unwrap(),
        READER,
        &folder,
        &r.1,
    );
    let other = record(
        &node,
        "o.json",
        processes[2].id().unwrap(),
        "other-requirements-1",
        &other_folder,
        &o.1,
    );
    let t87 = std::time::Instant::now();
    node.start().await;
    eprintln!("T87 setup started {:?}", t87.elapsed());
    for id in [&writer, &reader, &other] {
        eventually("the session", async || {
            let t = std::time::Instant::now();
            let live = is_live(&node, id).await;
            eprintln!(
                "T87 setup list {:?} live={live} at {:?}",
                t.elapsed(),
                t87.elapsed()
            );
            live.then_some(())
        })
        .await;
    }
    Setup {
        node,
        folder,
        writer,
        reader,
        other,
        _inboxes: (sockets, vec![w.0, r.0, o.0]),
        _processes: processes,
    }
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
        Reply::Requirement { requirement, .. } => serde_json::to_value(requirement).unwrap(),
        other => panic!("expected a requirement, got {other:?}"),
    }
}
fn create(sender: &str, text: &str, level: &str, parent: Option<&str>) -> Request {
    Request::CreateRequirement {
        sender: sender.into(),
        text: text.into(),
        level: Some(level.into()),
        parent: parent.map(str::to_owned),
        derived: false,
        status: None,
        verification: None,
        issues: vec![],
        note: "from the spec".into(),
    }
}
fn update(sender: &str, id: &str) -> Request {
    update_with(sender, id, None, vec![], vec![])
}
/// An update of only the status and the issue links.
fn update_with(
    sender: &str,
    id: &str,
    status: Option<String>,
    add_issues: Vec<u32>,
    remove_issues: Vec<u32>,
) -> Request {
    Request::UpdateRequirement {
        sender: sender.into(),
        id: id.into(),
        text: None,
        level: None,
        parent: None,
        derived: None,
        status,
        verification: None,
        add_issues,
        remove_issues,
        note: String::new(),
    }
}
/// Gives `role` (made once) to the session `id` from the admin page.
async fn assign(page: &AdminPage, id: &str, role: &str) {
    page.call(json!({"method": "save_role", "name": role, "prompt": format!("You keep the {role}."), "previous": null, "version": null}))
        .await;
    page.ok(json!({"method": "assign_role", "session_id": id, "role": role}))
        .await;
}

/* REQ-044: AC-11, AC-13: only a session with the requirements (or root) role creates and updates requirements; any session of the project reads them; the history names the session; a session of another project sees only its own. */
#[tokio::test(flavor = "multi_thread")]
async fn sessions_need_the_requirements_role_to_write() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    let refused = error(
        s.node
            .rpc(create(
                &s.writer,
                "Sessions message each other",
                "high",
                None,
            ))
            .await,
    );
    assert!(refused.contains("requirements or root role"), "{refused}");
    let user = format!("user:{}", Uuid::new_v4());
    assert!(
        error(s.node.rpc(create(&user, "As the user", "high", None)).await)
            .contains("the user edits on the admin page")
    );
    assert_eq!(
        fs::read_dir(&s.folder).unwrap().count(),
        0,
        "nothing is written in the project folder (AC-5)"
    );

    assign(&page, &s.writer, "requirements").await;
    let high = shown(
        s.node
            .rpc(create(
                &s.writer,
                "Sessions message each other",
                "high",
                None,
            ))
            .await,
    );
    assert_eq!(high["id"], "REQ-001");
    assert_eq!(high["status"], "draft");
    assert_eq!(
        high["history"][0]["who"],
        json!({"kind": "session", "name": WRITER})
    );
    assert_eq!(high["history"][0]["note"], "from the spec");
    let low = shown(
        s.node
            .rpc(create(
                &s.writer,
                "A send to an ended session is refused",
                "low",
                Some("REQ-001"),
            ))
            .await,
    );
    assert_eq!(
        (low["id"].clone(), low["parent"].clone()),
        (json!("REQ-002"), json!("REQ-001"))
    );
    let refused = error(
        s.node
            .rpc(create(&s.writer, "No parent", "low", None))
            .await,
    );
    assert!(
        refused.starts_with("parent:"),
        "AC-3 names the field: {refused}"
    );
    assert!(
        error(
            s.node
                .rpc(update_with(
                    &s.reader,
                    "REQ-001",
                    Some("approved".into()),
                    vec![],
                    vec![]
                ))
                .await
        )
        .contains("requirements or root role")
    );

    let approved = shown(
        s.node
            .rpc(update_with(
                &s.writer,
                "REQ-001",
                Some("approved".into()),
                vec![],
                vec![],
            ))
            .await,
    );
    assert_eq!(
        approved["history"][1]["fields"],
        json!([{"field": "status", "old": "draft", "new": "approved"}])
    );
    assert_eq!(approved["children"], json!(["REQ-002"]));
    let shown_by_reader = shown(
        s.node
            .rpc(Request::ShowRequirement {
                sender: s.reader.clone(),
                id: "REQ-002".into(),
            })
            .await,
    );
    assert_eq!(
        shown_by_reader["text"],
        "A send to an ended session is refused"
    );
    match s
        .node
        .rpc(Request::ListRequirements {
            sender: s.reader.clone(),
            level: None,
            status: None,
            gaps: false,
            query: Some("ended session".into()),
            limit: None,
        })
        .await
    {
        Reply::RequirementList { rows, table } => {
            assert_eq!(rows[0].id, "REQ-002");
            assert!(
                rows[0].snippet.as_deref().unwrap_or("").contains('['),
                "{:?}",
                rows[0].snippet
            );
            assert!(table.starts_with("| id | level |"), "{table}");
        }
        other => panic!("expected a list, got {other:?}"),
    }
    match s
        .node
        .rpc(Request::ListRequirements {
            sender: s.other.clone(),
            level: None,
            status: None,
            gaps: false,
            query: None,
            limit: None,
        })
        .await
    {
        Reply::RequirementList { rows, .. } => assert!(
            rows.is_empty(),
            "another project's session sees none: {rows:?}"
        ),
        other => panic!("expected a list, got {other:?}"),
    }
}

/* REQ-044: AC-12: linking issue #N to REQ-X through update_requirement adds REQ-X to #N's requirements with a history entry on #N; show_requirement then lists #N and show_issue lists REQ-X; unlinking takes it off. */
#[tokio::test(flavor = "multi_thread")]
async fn linking_issues_writes_on_the_issues() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    assign(&page, &s.writer, "requirements").await;
    shown(
        s.node
            .rpc(create(&s.writer, "Issues along the SDLC", "high", None))
            .await,
    );
    let issue = s
        .node
        .rpc(Request::CreateIssue {
            sender: s.reader.clone(),
            title: "Board lanes".into(),
            criteria: vec!["Lanes show".into()],
            owner: None,
            reviewer: None,
            qa_owner: None,
            next_step: String::new(),
            blocker: String::new(),
            waits_for: None,
            requirements: vec![],
            priority: None,
            note: String::new(),
            kind: None,
            version: None,
            release: None,
        })
        .await;
    assert!(matches!(issue, Reply::IssueShown { .. }), "{issue:?}");
    assert!(
        error(
            s.node
                .rpc(update_with(&s.writer, "REQ-001", None, vec![9], vec![]))
                .await
        )
        .contains("#9 not found")
    );

    let linked = shown(
        s.node
            .rpc(update_with(&s.writer, "REQ-001", None, vec![1], vec![]))
            .await,
    );
    assert_eq!(
        linked["issues"],
        json!([{"number": 1, "title": "Board lanes", "state": "defined"}])
    );
    assert_eq!(
        linked["history"].as_array().unwrap().len(),
        1,
        "only the issue changed"
    );
    let issue = match s
        .node
        .rpc(Request::ShowIssue {
            sender: s.reader.clone(),
            number: 1,
        })
        .await
    {
        Reply::IssueShown { issue } => serde_json::to_value(issue).unwrap(),
        other => panic!("expected the issue, got {other:?}"),
    };
    assert_eq!(issue["requirements"], json!(["REQ-001"]));
    let last = issue["history"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["who"], json!({"kind": "session", "name": WRITER}));
    assert_eq!(last["note"], "links REQ-001");

    let unlinked = shown(
        s.node
            .rpc(update_with(&s.writer, "REQ-001", None, vec![], vec![1]))
            .await,
    );
    assert_eq!(unlinked["issues"], json!([]));
    assert_eq!(
        error(s.node.rpc(update(&s.writer, "REQ-001")).await),
        "nothing to change"
    );
}

/// A new issue of the project, created by `sender`; its number.
async fn new_issue(s: &Setup, sender: &str, title: &str) -> u32 {
    match s
        .node
        .rpc(Request::CreateIssue {
            sender: sender.into(),
            title: title.into(),
            criteria: vec!["It works".into()],
            owner: None,
            reviewer: None,
            qa_owner: None,
            next_step: String::new(),
            blocker: String::new(),
            waits_for: None,
            requirements: vec![],
            priority: None,
            note: String::new(),
            kind: None,
            version: None,
            release: None,
        })
        .await
    {
        Reply::IssueShown { issue } => issue.issue.number,
        other => panic!("expected the issue, got {other:?}"),
    }
}
/// The history notes of issue `number`.
async fn issue_notes(s: &Setup, number: u32) -> Vec<Value> {
    match s
        .node
        .rpc(Request::ShowIssue {
            sender: s.reader.clone(),
            number,
        })
        .await
    {
        Reply::IssueShown { issue } => serde_json::to_value(issue).unwrap()["history"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| json!({"who": h["who"], "note": h["note"]}))
            .collect(),
        other => panic!("expected the issue, got {other:?}"),
    }
}

/* REQ-044: AC-29, AC-26: create_requirement with `issues` checks every issue first (an unknown one creates nothing and is named), then links each on the issue with its history entry; the result carries the label; the admin page's create form links as the user; a label given as an id is refused naming the id. */
#[tokio::test(flavor = "multi_thread")]
async fn creating_with_issues_links_them() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    assign(&page, &s.writer, "requirements").await;
    let six = new_issue(&s, &s.reader, "Board lanes").await;
    let seven = new_issue(&s, &s.reader, "Board cards").await;

    let mut unknown = create(&s.writer, "Lanes show the delivery", "high", None);
    if let Request::CreateRequirement { issues, .. } = &mut unknown {
        *issues = vec![six, 99];
    }
    let refused = error(s.node.rpc(unknown).await);
    assert!(refused.contains("#99 not found"), "{refused}");
    let listed = s
        .node
        .rpc(Request::ListRequirements {
            sender: s.reader.clone(),
            level: None,
            status: None,
            gaps: false,
            query: None,
            limit: None,
        })
        .await;
    match listed {
        Reply::RequirementList { rows, .. } => {
            assert!(rows.is_empty(), "nothing created: {rows:?}")
        }
        other => panic!("expected the list, got {other:?}"),
    }
    assert_eq!(
        issue_notes(&s, six).await.len(),
        1,
        "the issue is unchanged"
    );

    let mut linked = create(&s.writer, "Lanes show the delivery", "high", None);
    if let Request::CreateRequirement { issues, .. } = &mut linked {
        *issues = vec![seven, six];
    }
    let made = shown(s.node.rpc(linked).await);
    assert_eq!(made["id"], "REQ-001");
    assert_eq!(made["label"], format!("REQ-001 #{six} #{seven}"));
    assert_eq!(made["issues"].as_array().unwrap().len(), 2);
    for number in [six, seven] {
        let last = issue_notes(&s, number).await.last().unwrap().clone();
        assert_eq!(
            last,
            json!({"who": {"kind": "session", "name": WRITER}, "note": "links REQ-001: from the spec"})
        );
    }

    // The admin page's create form, as the user.
    let reply = page
        .ok(json!({"method": "user_save_requirement", "project": s.folder, "id": null, "version": null, "text": "Cards show the label", "level": "high", "parent": null, "derived": false, "status": "draft", "verification": ["test"], "issues": [six], "note": ""}))
        .await;
    assert_eq!(
        reply["requirement"]["label"],
        format!("REQ-002 #{six}"),
        "{reply}"
    );
    let last = issue_notes(&s, six).await.last().unwrap().clone();
    assert_eq!(
        last,
        json!({"who": {"kind": "user"}, "note": "links REQ-002"})
    );
    let (_, edit) = page
        .call(json!({"method": "user_save_requirement", "project": s.folder, "id": "REQ-002", "version": 1, "text": "Cards show the label", "level": "high", "parent": null, "derived": false, "status": "draft", "verification": ["test"], "issues": [seven], "note": ""}))
        .await;
    assert!(
        edit.to_string()
            .contains("only a new requirement links issues"),
        "{edit}"
    );

    let label = error(
        s.node
            .rpc(Request::ShowRequirement {
                sender: s.reader.clone(),
                id: format!("REQ-001 #{six}"),
            })
            .await,
    );
    assert_eq!(
        label,
        format!("id: give the id alone (REQ-001), not its label \"REQ-001 #{six}\"")
    );
}

/* REQ-044: AC-19..AC-23 on the bridge: the admin page lists a project's requirements with its projects and a revision, shows one, creates and edits as the user (history who user), refuses a stale edit with HTTP 409 and a field rule by name; the control socket cannot write as the user; a trace that cannot be built is shown as failed, with why. */
#[tokio::test(flavor = "multi_thread")]
async fn the_user_edits_on_the_admin_page() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    let empty = page
        .ok(json!({"method": "requirements", "project": s.folder}))
        .await;
    assert_eq!(empty["rows"], json!([]));
    assert_eq!(empty["revision"], 0);
    assert!(
        empty["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["folder"] == json!(s.folder)),
        "{empty}"
    );
    // No trace yet: the first read starts one (this folder is no git
    // repository, so it fails); the list never waits for it.
    assert_eq!(empty["trace"]["as_of"], json!(null), "{empty}");
    assert!(
        ["building", "failed"].contains(&empty["trace"]["state"].as_str().unwrap()),
        "{empty}"
    );

    let save = |id: Value, version: Value, text: &str, status: &str| {
        json!({"method": "user_save_requirement", "project": s.folder, "id": id, "version": version,
            "text": text, "level": "high", "parent": null, "derived": false, "status": status,
            "verification": ["test", "review"], "note": "from the page"})
    };
    let made = page
        .ok(save(
            Value::Null,
            Value::Null,
            "Text <b>kept</b> as **text**",
            "draft",
        ))
        .await;
    assert_eq!(made["result"], "requirement");
    assert_eq!(made["requirement"]["id"], "REQ-001");
    assert_eq!(made["requirement"]["text"], "Text <b>kept</b> as **text**");
    assert_eq!(
        made["requirement"]["history"][0]["who"],
        json!({"kind": "user", "name": "user"})
    );
    assert_eq!(
        made["requirement"]["verification"],
        json!(["test", "review"])
    );

    let edited = page
        .ok(save(
            json!("REQ-001"),
            json!(1),
            "Text kept as text",
            "approved",
        ))
        .await;
    assert_eq!(edited["requirement"]["version"], 2);
    let changed: Vec<Value> = edited["requirement"]["history"][1]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].clone())
        .collect();
    assert_eq!(changed, [json!("text"), json!("status")]);
    let (status, stale) = page
        .call(save(
            json!("REQ-001"),
            json!(1),
            "From an old page",
            "approved",
        ))
        .await;
    assert_eq!(status, 409, "{stale}");
    assert_eq!(
        stale["message"],
        "REQ-001 changed since it was read (version 2)"
    );
    let (_, refused) = page
        .call(json!({"method": "user_save_requirement", "project": s.folder, "id": null, "version": null,
            "text": "Low without parent", "level": "low", "parent": null, "derived": false, "status": "draft",
            "verification": ["test"], "note": ""}))
        .await;
    assert_eq!(
        refused["message"],
        "parent: a low-level requirement needs a high-level parent or derived"
    );

    let list = page
        .ok(json!({"method": "requirements", "project": s.folder, "status": "approved"}))
        .await;
    assert_eq!(list["rows"].as_array().unwrap().len(), 1);
    assert_eq!(list["revision"], 2);
    let (_, gaps) = page
        .call(json!({"method": "requirements", "project": s.folder, "gap": "G-1"}))
        .await;
    assert_eq!(gaps["result"], "error", "{gaps}");
    assert!(
        gaps["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("gaps need the trace")),
        "no trace yet (this folder is no git repository): a gap filter is refused, not an empty list: {gaps}"
    );
    let detail = page
        .ok(json!({"method": "requirement", "project": s.folder, "id": "REQ-001"}))
        .await;
    assert_eq!(detail["requirement"]["text"], "Text kept as text");
    // This folder is no git repository: the trace fails and says why.
    let summary = eventually("the failed trace", async || {
        let reply = page
            .ok(json!({"method": "trace_summary", "project": s.folder}))
            .await;
        (reply["trace"]["state"] == "failed").then_some(reply)
    })
    .await;
    assert!(
        summary["trace"]["error"]
            .as_str()
            .is_some_and(|e| e.contains("git ls-files")),
        "{summary}"
    );
    assert_eq!(summary["trace"]["counts"]["G-9"], 0);

    let socket = error(
        s.node
            .rpc(Request::UserSaveRequirement {
                project: s.folder.clone(),
                id: None,
                version: None,
                text: "From the socket".into(),
                level: "high".into(),
                parent: None,
                derived: false,
                status: "draft".into(),
                verification: vec!["test".into()],
                issues: vec![],
                note: String::new(),
            })
            .await,
    );
    assert!(socket.contains("Only the admin page"), "{socket}");
}

/* REQ-044: AC-11 with REQ-028: root lets a session write requirements only
when that session holds root itself; a session that only took the root
holder's name acts with no role and is refused. */
#[tokio::test(flavor = "multi_thread")]
async fn root_writes_only_for_the_session_holding_it() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    page.ok(json!({"method": "assign_role", "session_id": s.reader, "role": "root"}))
        .await;
    let sockets = tempfile::Builder::new()
        .prefix("sb-rq-")
        .tempdir_in("/tmp")
        .unwrap();
    let path = sockets.path().join("i.sock");
    let _listener = UnixListener::bind(&path).unwrap();
    let process = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let impostor = record(
        &s.node,
        "i.json",
        process.id().unwrap(),
        READER,
        &s.folder,
        &path,
    );
    eventually("the impostor", async || {
        is_live(&s.node, &impostor).await.then_some(())
    })
    .await;
    let refused = error(
        s.node
            .rpc(create(&impostor, "Taken by name", "high", None))
            .await,
    );
    assert!(
        refused.contains("requirements or root role") && refused.contains("acts with no role"),
        "{refused}"
    );
    let written = shown(
        s.node
            .rpc(create(&s.reader, "Written by root", "high", None))
            .await,
    );
    assert_eq!(written["id"], "REQ-001");
}

/* REQ-044: AC-12: when an issue cannot be written after the requirement
was (issues.db held by another program), the reply names each step and
nothing is retried: the requirement is updated, no issue is linked. */
#[tokio::test(flavor = "multi_thread")]
async fn a_locked_issue_store_is_reported_step_by_step() {
    let t87 = std::time::Instant::now();
    let s = setup().await;
    eprintln!("T87 test setup {:?}", t87.elapsed());
    let page = AdminPage::open(&s.node).await;
    eprintln!("T87 test admin {:?}", t87.elapsed());
    assign(&page, &s.writer, "requirements").await;
    eprintln!("T87 test assign {:?}", t87.elapsed());
    shown(
        s.node
            .rpc(create(&s.writer, "Issues along the SDLC", "high", None))
            .await,
    );
    for title in ["Board lanes", "Card dialog"] {
        let issue = s
            .node
            .rpc(Request::CreateIssue {
                sender: s.reader.clone(),
                title: title.into(),
                criteria: vec![],
                owner: None,
                reviewer: None,
                qa_owner: None,
                next_step: String::new(),
                blocker: String::new(),
                waits_for: None,
                requirements: vec![],
                priority: None,
                note: String::new(),
                kind: None,
                version: None,
                release: None,
            })
            .await;
        assert!(matches!(issue, Reply::IssueShown { .. }), "{issue:?}");
    }
    let id = session_bridge::project_store::project_id(&s.folder).unwrap();
    let holder = rusqlite::Connection::open(s.node.data().join(id).join("issues.db")).unwrap();
    eprintln!("T87 test created {:?}", t87.elapsed());
    holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
    eprintln!("T87 test locked {:?}", t87.elapsed());
    let reply = error(
        s.node
            .rpc(update_with(
                &s.writer,
                "REQ-001",
                Some("approved".into()),
                vec![1, 2],
                vec![],
            ))
            .await,
    );
    eprintln!("T87 test replied {:?}", t87.elapsed());
    holder.execute_batch("ROLLBACK").unwrap();
    assert!(
        reply.starts_with("REQ-001 updated; #1 not linked: ")
            && reply.contains("locked")
            && reply.contains("; #2 not tried. Nothing else was changed"),
        "{reply}"
    );
    let shown_now = shown(
        s.node
            .rpc(Request::ShowRequirement {
                sender: s.reader.clone(),
                id: "REQ-001".into(),
            })
            .await,
    );
    assert_eq!(shown_now["status"], "approved");
    assert_eq!(shown_now["issues"], json!([]));
}

/// Sends `calls` (id, tool, arguments) to the MCP server and returns each
/// answer by id.
async fn mcp_calls(
    input: &mut tokio::process::ChildStdin,
    output: &mut tokio::io::Lines<tokio::io::BufReader<tokio::process::ChildStdout>>,
    calls: &[(u64, &str, Value)],
) -> std::collections::BTreeMap<u64, Value> {
    use tokio::io::AsyncWriteExt;
    for (id, name, arguments) in calls {
        let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":name,"arguments":arguments}});
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }
    let mut answers = std::collections::BTreeMap::new();
    while answers.len() < calls.len() {
        let line = tokio::time::timeout(std::time::Duration::from_secs(10), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        if let Some(id) = response["id"]
            .as_u64()
            .filter(|id| calls.iter().any(|(sent, ..)| sent == id))
        {
            answers.insert(id, response);
        }
    }
    answers
}
/// The JSON a tool call answered with.
fn tool_result(response: &Value) -> Value {
    assert!(response.get("error").is_none(), "{response}");
    serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

/* REQ-044: AC-10, AC-11, AC-13 over MCP: the requirement tools take the
calling session from the MCP launch (no sender), read the caller's own
project, refuse a write without the requirements role, refuse a sender
argument as an unknown field, and record a write with the caller's name. */
#[tokio::test(flavor = "multi_thread")]
async fn requirement_tools_through_mcp() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    const CALLER: &str = "shop-mcp-1";
    let s = setup().await;
    let sockets = tempfile::Builder::new()
        .prefix("sb-rq-")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&dir).unwrap();
    let path = dir.join("m.sock");
    let _listener = UnixListener::bind(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    // The MCP server's parent is this test process: it is the caller.
    let caller = record(
        &s.node,
        "m.json",
        std::process::id(),
        CALLER,
        &s.folder,
        &path,
    );
    eventually("the caller", async || {
        is_live(&s.node, &caller).await.then_some(())
    })
    .await;
    let mut mcp = s
        .node
        .cli_command(&["mcp"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    for request in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"requirements-test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    ] {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
    }
    let answers = mcp_calls(
        &mut input,
        &mut output,
        &[
            (2, "list_requirements", json!({})),
            (
                3,
                "create_requirement",
                json!({"text": "Sessions message each other"}),
            ),
            (
                4,
                "create_requirement",
                json!({"text": "As another", "sender": s.writer}),
            ),
        ],
    )
    .await;
    assert_eq!(tool_result(&answers[&2])["rows"], json!([]));
    assert!(
        answers[&3]
            .to_string()
            .contains("requirements or root role"),
        "{}",
        answers[&3]
    );
    // rmcp answers a parameter it cannot read as a failed tool call.
    assert_eq!(answers[&4]["result"]["isError"], true, "{}", answers[&4]);
    assert!(
        answers[&4]["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|m| m.contains("unknown field `sender`")),
        "{}",
        answers[&4]
    );

    let page = AdminPage::open(&s.node).await;
    assign(&page, &caller, "requirements").await;
    let answers = mcp_calls(
        &mut input,
        &mut output,
        &[(
            5,
            "create_requirement",
            json!({"text": "Sessions message each other"}),
        )],
    )
    .await;
    let created = &tool_result(&answers[&5])["requirement"];
    assert_eq!(created["id"], "REQ-001");
    assert_eq!(
        created["history"][0]["who"],
        json!({"kind": "session", "name": CALLER})
    );
    let answers = mcp_calls(
        &mut input,
        &mut output,
        &[(6, "show_requirement", json!({"id": "REQ-001"}))],
    )
    .await;
    assert_eq!(
        tool_result(&answers[&6])["requirement"]["text"],
        "Sessions message each other"
    );
    assert_eq!(tool_result(&answers[&6])["requirement"]["label"], "REQ-001");
    let answers = mcp_calls(
        &mut input,
        &mut output,
        &[(7, "list_requirements", json!({}))],
    )
    .await;
    // AC-26: rows carry the label; the table's id column shows it.
    assert_eq!(tool_result(&answers[&7])["rows"][0]["label"], "REQ-001");
    drop(input);
}

/* REQ-044: AC-12: two links to the same issue made at the same time both
survive: each is applied to the issue as it is inside the issue store's own
write transaction, never as a list planned from an earlier read. */
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_links_to_one_issue_both_survive() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    assign(&page, &s.writer, "requirements").await;
    for text in ["Issues along the SDLC", "Requirements trace to issues"] {
        shown(s.node.rpc(create(&s.writer, text, "high", None)).await);
    }
    const ROUNDS: u32 = 8;
    for _ in 0..ROUNDS {
        let issue = s
            .node
            .rpc(Request::CreateIssue {
                sender: s.reader.clone(),
                title: "Shared".into(),
                criteria: vec![],
                owner: None,
                reviewer: None,
                qa_owner: None,
                next_step: String::new(),
                blocker: String::new(),
                waits_for: None,
                requirements: vec![],
                priority: None,
                note: String::new(),
                kind: None,
                version: None,
                release: None,
            })
            .await;
        assert!(matches!(issue, Reply::IssueShown { .. }), "{issue:?}");
    }
    for number in 1..=ROUNDS {
        let (a, b) = tokio::join!(
            s.node.rpc(update_with(
                &s.writer,
                "REQ-001",
                None,
                vec![number],
                vec![]
            )),
            s.node.rpc(update_with(
                &s.writer,
                "REQ-002",
                None,
                vec![number],
                vec![]
            )),
        );
        shown(a);
        shown(b);
        let issue = match s
            .node
            .rpc(Request::ShowIssue {
                sender: s.reader.clone(),
                number,
            })
            .await
        {
            Reply::IssueShown { issue } => serde_json::to_value(issue).unwrap(),
            other => panic!("expected the issue, got {other:?}"),
        };
        let mut linked: Vec<String> =
            serde_json::from_value(issue["requirements"].clone()).unwrap();
        linked.sort();
        assert_eq!(linked, ["REQ-001", "REQ-002"], "#{number}");
    }
}

/* REQ-044: AC-12: a field resent at its current value with issues to link
is not a refusal: the requirement stays unchanged and the links are
written. A gap filter needs the trace: here (no git repository) it says
why the trace failed. */
#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_field_does_not_block_links() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    assign(&page, &s.writer, "requirements").await;
    shown(
        s.node
            .rpc(create(&s.writer, "Issues along the SDLC", "high", None))
            .await,
    );
    let issue = s
        .node
        .rpc(Request::CreateIssue {
            sender: s.reader.clone(),
            title: "Board lanes".into(),
            criteria: vec![],
            owner: None,
            reviewer: None,
            qa_owner: None,
            next_step: String::new(),
            blocker: String::new(),
            waits_for: None,
            requirements: vec![],
            priority: None,
            note: String::new(),
            kind: None,
            version: None,
            release: None,
        })
        .await;
    assert!(matches!(issue, Reply::IssueShown { .. }), "{issue:?}");
    let linked = shown(
        s.node
            .rpc(update_with(
                &s.writer,
                "REQ-001",
                Some("draft".into()),
                vec![1],
                vec![],
            ))
            .await,
    );
    assert_eq!(linked["issues"][0]["number"], 1);
    assert_eq!(linked["history"].as_array().unwrap().len(), 1, "unchanged");
    assert_eq!(
        error(
            s.node
                .rpc(update_with(
                    &s.writer,
                    "REQ-001",
                    Some("draft".into()),
                    vec![],
                    vec![]
                ))
                .await
        ),
        "nothing to change",
        "with nothing to link it is still refused"
    );
    let refused = error(
        s.node
            .rpc(Request::ListRequirements {
                sender: s.reader.clone(),
                level: None,
                status: None,
                gaps: true,
                query: None,
                limit: None,
            })
            .await,
    );
    assert!(
        refused.starts_with("the trace failed: git ls-files"),
        "a gap filter waits for the trace, which says why it failed: {refused}"
    );
}

/// Makes `folder` a git repository tracking `files`.
fn git_repo(folder: &Path, files: &[(&str, &str)]) {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q"]);
    for (path, text) in files {
        let full = folder.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    let mut add = vec!["add", "--"];
    add.extend(files.iter().map(|(p, _)| *p));
    git(&add);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-qm",
        "fixture",
    ]);
}

/* REQ-044: AC-14 (store), AC-22, AC-21, AC-5, AC-28: the bridge traces a
project from its store and its issues: `trace --check` fails on G-1, G-6 and
G-8 and names them; the tab's summary counts them, a gap filter lists them, a
detail shows its tests; the tool gives the same report; nothing is written
in the project folder; a link added after the register was committed brings
G-8 back. */
#[tokio::test(flavor = "multi_thread")]
async fn the_bridge_traces_the_store_and_the_issues() {
    let s = setup().await;
    git_repo(
        &s.folder,
        &[
            ("tests/a.rs", "/* REQ-002: kept */\n#[test]\nfn a() {}\n"),
            (
                "docs/requirements.md",
                "# Requirements\n\n- REQ-001: An older text\n",
            ),
        ],
    );
    let page = AdminPage::open(&s.node).await;
    assign(&page, &s.writer, "requirements").await;
    for text in ["Sessions message each other", "Messages are kept"] {
        let mut request = create(&s.writer, text, "high", None);
        if let Request::CreateRequirement { status, .. } = &mut request {
            *status = Some("approved".into());
        }
        shown(s.node.rpc(request).await);
    }
    let issue = s
        .node
        .rpc(Request::CreateIssue {
            sender: s.reader.clone(),
            title: "Keep messages".into(),
            criteria: vec![],
            owner: None,
            reviewer: None,
            qa_owner: None,
            next_step: String::new(),
            blocker: String::new(),
            waits_for: None,
            requirements: vec!["REQ-002".into()],
            priority: None,
            note: String::new(),
            kind: None,
            version: None,
            release: None,
        })
        .await;
    assert!(matches!(issue, Reply::IssueShown { .. }), "{issue:?}");
    let before: Vec<_> = fs::read_dir(&s.folder)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();

    let output = s
        .node
        .cli_command(&["trace", "--check"])
        .current_dir(&s.folder)
        .env("PWD", &s.folder)
        .output()
        .await
        .unwrap();
    let report = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "{report}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for line in [
        "G-1 REQ-001: approved and verified by test, but no test names it",
        "G-6 REQ-001: approved, but no issue names it",
        "G-8 docs/requirements.md: the committed register differs from an export of the store",
        // The row starts with the label: the id and the issue naming it (AC-30).
        "REQ-002 #1 high approved [test]; tests: tests/a.rs:1; issues: #1",
    ] {
        assert!(report.contains(line), "missing {line:?} in\n{report}");
    }
    assert!(!report.contains("issues not available"), "{report}");

    let summary = eventually("the summary", async || {
        let reply = page
            .ok(json!({"method": "trace_summary", "project": s.folder}))
            .await;
        (reply["trace"]["state"] == "ready").then_some(reply)
    })
    .await;
    let counts = &summary["trace"]["counts"];
    assert_eq!(
        (
            counts["G-1"].clone(),
            counts["G-6"].clone(),
            counts["G-8"].clone()
        ),
        (json!(1), json!(1), json!(1)),
        "{summary}"
    );
    assert_eq!(summary["trace"]["mode"], "annotation");
    let filtered = page
        .ok(json!({"method": "requirements", "project": s.folder, "gap": "G-6"}))
        .await;
    let ids: Vec<&str> = filtered["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["REQ-001"], "{filtered}");
    let detail = page
        .ok(json!({"method": "requirement", "project": s.folder, "id": "REQ-002"}))
        .await;
    assert_eq!(
        detail["requirement"]["tests"],
        json!([{"file": "tests/a.rs", "line": 1}]),
        "{detail}"
    );
    assert_eq!(detail["trace"]["state"], "ready");

    match s
        .node
        .rpc(Request::TraceRequirements {
            sender: s.reader.clone(),
            format: Some("csv".into()),
        })
        .await
    {
        Reply::TraceReport { report, fails } => {
            assert!(fails);
            assert!(
                report.starts_with("record,requirement,label,gap,"),
                "{report}"
            );
            // The label column sits beside the id (AC-30).
            assert!(report.contains("gap,REQ-001,REQ-001,G-6,"), "{report}");
        }
        other => panic!("expected the report, got {other:?}"),
    }
    let after: Vec<_> = fs::read_dir(&s.folder)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        before, after,
        "the trace writes nothing in the project folder"
    );
    // G-8 compares the committed register: a working copy equal to the
    // export does not clear it; committing it does.
    // The export lists the issue naming REQ-002 (A-1, AC-27).
    let export = "# Requirements\n\n- REQ-001: Sessions message each other\n\n- REQ-002: Messages are kept\n  issues: #1\n";
    fs::write(s.folder.join("docs/requirements.md"), export).unwrap();
    let trace_text = async || {
        let output = s
            .node
            .cli_command(&["trace"])
            .current_dir(&s.folder)
            .env("PWD", &s.folder)
            .output()
            .await
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(
        trace_text().await.contains("G-8 docs/requirements.md"),
        "the working copy alone"
    );
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&s.folder)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qam",
            "export",
        ])
        .status()
        .unwrap();
    assert!(committed.success());
    let traced = trace_text().await;
    assert!(!traced.contains("G-8"), "committed: {traced}");
    // AC-28: a link made after the commit: the committed register is stale.
    shown(
        s.node
            .rpc(update_with(&s.writer, "REQ-001", None, vec![1], vec![]))
            .await,
    );
    eventually("G-8 after the link", async || {
        trace_text()
            .await
            .contains("G-8 docs/requirements.md")
            .then_some(())
    })
    .await;
}

/* REQ-044: AC-6, AC-7, AC-9 through the CLI: `requirements export` prints
the register and writes no file; with --out it writes that file whole;
`requirements import` puts it into a project without requirements (each
with one history row, who import and "import from <file>"), and a second
import is refused and changes nothing. */
#[tokio::test(flavor = "multi_thread")]
async fn export_and_import_through_the_cli() {
    let s = setup().await;
    let page = AdminPage::open(&s.node).await;
    assign(&page, &s.writer, "requirements").await;
    shown(
        s.node
            .rpc(create(
                &s.writer,
                "Sessions message each other",
                "high",
                None,
            ))
            .await,
    );
    shown(
        s.node
            .rpc(create(
                &s.writer,
                "A send to an ended session is refused",
                "low",
                Some("REQ-001"),
            ))
            .await,
    );
    let run = async |folder: &Path, args: &[&str]| {
        let output = s
            .node
            .cli_command(args)
            .current_dir(folder)
            .env("PWD", folder)
            .output()
            .await
            .unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let expected = "# Requirements\n\n- REQ-001: Sessions message each other\n  status: draft\n\n- REQ-002: A send to an ended session is refused\n  level: low; parent: REQ-001; status: draft\n";
    let (code, printed, err) = run(&s.folder, &["requirements", "export"]).await;
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(printed, expected);
    assert_eq!(
        fs::read_dir(&s.folder).unwrap().count(),
        0,
        "export writes no file (AC-6)"
    );
    let (code, printed, err) = run(
        &s.folder,
        &["requirements", "export", "--out", "requirements.md"],
    )
    .await;
    assert_eq!((code, printed.as_str()), (Some(0), ""), "{err}");
    assert_eq!(
        fs::read_to_string(s.folder.join("requirements.md")).unwrap(),
        expected
    );

    let other = s.node.home.path().join("work/other");
    let file = s.folder.join("requirements.md");
    let file_arg = file.to_str().unwrap();
    let (code, printed, err) = run(&other, &["requirements", "import", file_arg]).await;
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(
        printed,
        format!("Imported 2 requirements from {file_arg}\n")
    );
    let imported = match s
        .node
        .rpc(Request::ShowRequirement {
            sender: s.other.clone(),
            id: "REQ-002".into(),
        })
        .await
    {
        Reply::Requirement { requirement, .. } => serde_json::to_value(requirement).unwrap(),
        other => panic!("expected the requirement, got {other:?}"),
    };
    assert_eq!(imported["parent"], "REQ-001");
    assert_eq!(imported["level"], "low");
    let history = imported["history"].as_array().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0]["who"],
        json!({"kind": "import", "name": file_arg})
    );
    assert_eq!(history[0]["note"], format!("import from {file_arg}"));
    // The round trip (AC-7): the other project exports the same bytes.
    let (_, again, _) = run(&other, &["requirements", "export"]).await;
    assert_eq!(again, expected);

    let (code, _, err) = run(&other, &["requirements", "import", file_arg]).await;
    assert_ne!(code, Some(0));
    assert!(
        err.contains("already has requirements; nothing was imported"),
        "{err}"
    );
    let (_, after, _) = run(&other, &["requirements", "export"]).await;
    assert_eq!(after, expected, "a refused import changes nothing");
}
