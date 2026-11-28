//! Issue workflows (REQ-048) end to end: a bridge with its own home, fake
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

const DEV: &str = "shop-developer-1";
const REVIEWER: &str = "shop-reviewer-1";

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
fn create(sender: &str, title: &str) -> Request {
    Request::CreateIssue {
        sender: sender.into(),
        title: title.into(),
        criteria: vec!["It works".into()],
        owner: Some(DEV.into()),
        reviewer: None,
        qa_owner: None,
        next_step: String::new(),
        blocker: String::new(),
        waits_for: None,
        requirements: Vec::new(),
        priority: None,
        note: "new".into(),
    }
}
fn moving(sender: &str, number: u32, to: &str, result: Option<&str>, evidence: &str) -> Request {
    Request::MoveIssue {
        sender: sender.into(),
        number,
        to: to.into(),
        note: format!("to {to}"),
        result: result.map(str::to_owned),
        evidence: evidence.into(),
        commit: String::new(),
    }
}
async fn listed(node: &Node, sender: &str, include_closed: bool) -> Vec<(u32, String)> {
    match node
        .rpc(Request::ListIssues {
            sender: sender.into(),
            state: None,
            owner: None,
            blocked: None,
            include_closed,
            query: None,
            limit: None,
        })
        .await
    {
        Reply::IssueList { rows, .. } => rows
            .into_iter()
            .map(|r| (r.number, r.state.to_string()))
            .collect(),
        other => panic!("not a list: {other:?}"),
    }
}

/// todo (start) -> doing -> review -> done, guarded by an owner, the
/// reviewer role and root with PASS and evidence; `*open -> dropped`.
fn custom() -> Value {
    json!({
        "states": [
            {"id": "todo", "label": "To do", "start": true, "open": true},
            {"id": "doing", "label": "Doing", "open": true},
            {"id": "review", "label": "Review <b>", "open": true},
            {"id": "done", "label": "Done", "open": false},
            {"id": "dropped", "label": "Dropped", "open": false}
        ],
        "transitions": [
            {"from": "todo", "to": "doing", "guard": {"owner": true}},
            {"from": "doing", "to": "review", "guard": {"roles": ["reviewer"]}},
            {"from": "review", "to": "done",
             "guard": {"result": "pass", "evidence": true, "roles": ["root"]}},
            {"from": "*open", "to": "dropped", "guard": {"note_label": "reason"}}
        ]
    })
}

/* REQ-048: AC-5..AC-10: the admin page reads the default workflow, checks
and saves a new one (every error reported, a stale version 409, removed
states' issues moved with a mapping, one `workflow` entry each); the
control socket cannot save; sessions' moves follow it, with role guards
from the roles they act in (root only for the session that holds it, not
one that took its name) and the user never refused by roles; show_issue
and the board list the moves with their guards; list_issues lists the
workflow's open states; the workflow survives a restart. */
#[tokio::test]
async fn the_user_sets_the_workflow_and_moves_follow_it() {
    let mut node = Node::new("a", None);
    let folder: PathBuf = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-wf-")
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
    let sleeper = || {
        Command::new("/bin/sleep")
            .arg("300")
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    };
    let (_dev_inbox, dev_path) = bind("dev.sock");
    let (_rev_inbox, rev_path) = bind("rev.sock");
    let (_imp_inbox, imp_path) = bind("imp.sock");
    let (reviewer_process, impostor_process) = (sleeper(), sleeper());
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
        &rev_path,
    );
    // Another session that takes the reviewer's name.
    let impostor = record(
        &node,
        "imp.json",
        impostor_process.id().unwrap(),
        REVIEWER,
        &folder,
        &imp_path,
    );
    node.start().await;
    for id in [&dev, &reviewer, &impostor] {
        eventually("the session", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;

    shown(node.rpc(create(&dev, "One")).await);
    shown(node.rpc(create(&dev, "Two")).await);
    shown(node.rpc(moving(&dev, 2, "in-progress", None, "")).await);

    // AC-5: no saved workflow: the default, version 0.
    let read = page
        .ok(json!({"method": "workflow", "project": folder}))
        .await;
    assert_eq!(
        (read["version"].clone(), read["default"].clone()),
        (json!(0), json!(true))
    );
    assert_eq!(read["workflow"]["states"].as_array().unwrap().len(), 7);
    assert_eq!(read["counts"], json!({"defined": 1, "in-progress": 1}));
    assert_eq!(
        (read["warnings"].clone(), read["errors"].clone()),
        (json!([]), json!([]))
    );

    // AC-6, AC-7: a check reports every error at its state or transition.
    let check = page
        .ok(json!({"method": "workflow_check", "project": folder, "workflow": custom()}))
        .await;
    assert_eq!(check["result"], "workflow_check");
    assert_eq!(
        check["errors"],
        json!([
            {"text": "State defined: is removed but holds 1 issue; choose a state for them",
             "state": "defined"},
            {"text": "State in-progress: is removed but holds 1 issue; choose a state for them",
             "state": "in-progress"}
        ])
    );
    assert_eq!(check["moving"], json!({"defined": 1, "in-progress": 1}));
    let mapping = json!({"defined": "todo", "in-progress": "doing"});
    let check = page
        .ok(
            json!({"method": "workflow_check", "project": folder, "workflow": custom(),
            "moves": mapping}),
        )
        .await;
    assert_eq!(check["errors"], json!([]));
    assert_eq!(check["moving"], json!({"defined": 1, "in-progress": 1}));
    assert_eq!(
        check["warnings"],
        json!([]),
        "reviewer and root are known roles"
    );
    let mut broken = custom();
    broken["states"][0]["start"] = json!(false);
    broken["transitions"][1]["to"] = json!("nowhere");
    let (_, refused) = page
        .call(
            json!({"method": "user_save_workflow", "project": folder, "version": 0,
            "workflow": broken, "moves": mapping}),
        )
        .await;
    let message = refused["message"].as_str().unwrap();
    assert!(
        message.contains("no state nowhere") && message.contains("No start state"),
        "{refused}"
    );
    let (status, stale) = page
        .call(
            json!({"method": "user_save_workflow", "project": folder, "version": 3,
            "workflow": custom(), "moves": mapping}),
        )
        .await;
    assert_eq!(status, 409, "{stale}");

    // AC-8: the control socket cannot save a workflow.
    let socket = error(
        node.rpc(Request::UserSaveWorkflow {
            project: folder.clone(),
            version: 0,
            workflow: serde_json::from_value(custom()).unwrap(),
            moves: Default::default(),
        })
        .await,
    );
    assert!(socket.contains("admin page"), "{socket}");
    let unchanged = page
        .ok(json!({"method": "workflow", "project": folder}))
        .await;
    assert_eq!(unchanged["version"], 0);

    let saved = page
        .ok(
            json!({"method": "user_save_workflow", "project": folder, "version": 0,
            "workflow": custom(), "moves": mapping}),
        )
        .await;
    assert_eq!(
        (saved["version"].clone(), saved["default"].clone()),
        (json!(1), json!(false))
    );
    assert_eq!(saved["counts"], json!({"doing": 1, "todo": 1}));

    // AC-7, AC-9: one workflow entry; the moves with their guards.
    let one = shown(
        node.rpc(Request::ShowIssue {
            sender: dev.clone(),
            number: 1,
        })
        .await,
    );
    assert_eq!(one["state"], "todo");
    let entry = one["history"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (
            entry["kind"].clone(),
            entry["who"].clone(),
            entry["note"].clone()
        ),
        (
            json!("workflow"),
            json!({"kind": "user"}),
            json!("workflow changed: defined removed")
        )
    );
    assert_eq!(one["allowed_targets"], json!(["doing", "dropped"]));
    assert_eq!(
        one["moves"],
        json!([
            {"to": "doing", "label": "Doing", "guard": ["owner"]},
            {"to": "dropped", "label": "Dropped", "guard": ["reason"]}
        ])
    );

    // AC-3, AC-4: role guards from the role a session acts in.
    let unknown = error(node.rpc(moving(&dev, 2, "qa", None, "")).await);
    assert!(unknown.contains("Unknown state qa"), "{unknown}");
    let no_role = error(node.rpc(moving(&dev, 2, "review", None, "")).await);
    assert!(
        no_role.ends_with("needs role: one of reviewer"),
        "{no_role}"
    );
    page.ok(json!({"method": "assign_role", "session_id": reviewer, "role": "reviewer"}))
        .await;
    let review = shown(node.rpc(moving(&reviewer, 2, "review", None, "")).await);
    assert_eq!(review["state"], "review");
    assert_eq!(
        review["moves"][0],
        json!({"to": "done", "label": "Done",
            "guard": ["result PASS", "evidence", "roles: root"]})
    );
    page.ok(json!({"method": "assign_role", "session_id": reviewer, "role": "root"}))
        .await;
    let taken = error(
        node.rpc(moving(&impostor, 2, "done", Some("pass"), "read it"))
            .await,
    );
    assert!(taken.ends_with("needs role: one of root"), "{taken}");
    let done = shown(
        node.rpc(moving(&reviewer, 2, "done", Some("pass"), "read it"))
            .await,
    );
    assert_eq!(done["state"], "done");
    assert_eq!(done["allowed_targets"], json!([]));

    // The user is never refused by roles, but its other guard items apply.
    for (to, version) in [("doing", 2), ("review", 3)] {
        let moved = page
            .ok(
                json!({"method": "user_move_issue", "project": folder, "number": 1,
                "version": version, "to": to, "note": "by the user"}),
            )
            .await;
        assert_eq!(moved["issue"]["state"], to, "{moved}");
    }
    let (_, needs) = page
        .call(
            json!({"method": "user_move_issue", "project": folder, "number": 1,
            "version": 4, "to": "done", "note": "ship", "result": "pass"}),
        )
        .await;
    assert!(
        needs["message"]
            .as_str()
            .unwrap()
            .ends_with("needs evidence"),
        "{needs}"
    );

    // AC-10: list_issues lists the workflow's open states by default.
    assert_eq!(listed(&node, &dev, false).await, [(1, "review".to_owned())]);
    assert_eq!(listed(&node, &dev, true).await.len(), 2);

    // The board's lanes and its final count.
    let board = page
        .ok(json!({"method": "issues", "project": folder}))
        .await;
    let lanes: Vec<(Value, Value, Value)> = board["states"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["id"].clone(), s["label"].clone(), s["final"].clone()))
        .collect();
    assert_eq!(
        lanes,
        [
            (json!("todo"), json!("To do"), json!(false)),
            (json!("doing"), json!("Doing"), json!(false)),
            (json!("review"), json!("Review <b>"), json!(false)),
            (json!("done"), json!("Done"), json!(true)),
            (json!("dropped"), json!("Dropped"), json!(true)),
        ]
    );
    assert_eq!(board["closed_count"], 1);
    assert_eq!(board["cards"].as_array().unwrap().len(), 1);

    // AC-5: the saved workflow survives a restart.
    node.stop().await;
    node.start().await;
    let page = AdminPage::open(&node).await;
    let again = page
        .ok(json!({"method": "workflow", "project": folder}))
        .await;
    assert_eq!(
        (again["version"].clone(), again["default"].clone()),
        (json!(1), json!(false))
    );
    assert_eq!(again["workflow"], saved["workflow"]);
    node.stop().await;
    drop((reviewer_process, impostor_process));
}
