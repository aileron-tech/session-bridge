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
/* REQ-060: issue request fixtures use the single current assigned field. */
fn create(sender: &str, title: &str) -> Request {
    Request::CreateIssue {
        sender: sender.into(),
        title: title.into(),
        criteria: vec!["It works".into()],
        assigned: None,
        next_step: String::new(),
        blocker: String::new(),
        waits_for: None,
        requirements: Vec::new(),
        priority: None,
        note: "new".into(),
        kind: None,
        version: None,
        release: None,
    }
}
/* REQ-060: delivery fixtures use provisioned roles, assign through a PM and link a release. */
async fn delivery_project(page: &AdminPage, folder: &Path, manager: &str) {
    page.ok(json!({"method":"assign_role", "session_id":manager, "role":"project-manager"}))
        .await;
    page.ok(json!({"method":"user_create_release", "project":folder,
        "version":"1.0.0", "title":"Delivery", "criteria":["Verified"], "note":"Plan delivery"}))
        .await;
}
fn create_delivery(sender: &str, title: &str, assigned: Option<&str>) -> Request {
    let mut request = create(sender, title);
    if let Request::CreateIssue {
        assigned: current,
        release,
        ..
    } = &mut request
    {
        *current = assigned.map(str::to_owned);
        *release = Some("1.0.0".into());
    }
    request
}
fn clear_phase_rules(workflow: &mut Value) {
    for state in workflow["states"].as_array_mut().unwrap() {
        state["rules"] = json!([]);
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
            assigned: None,
            blocked: None,
            include_closed,
            query: None,
            limit: None,
            kind: Some("issue".into()),
            release: None,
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
    delivery_project(&page, &folder, &dev).await;
    for number in [1, 2] {
        let request: Request = serde_json::from_value(json!({"method":"update_issue",
            "sender":dev,"number":number,"release":"1.0.0","note":"Plan current work"}))
        .unwrap();
        shown(node.rpc(request).await);
    }
    page.ok(json!({"method":"assign_role","session_id":dev,"role":"developer"}))
        .await;
    let queued = page
        .ok(json!({"method":"issue","project":folder,"number":2}))
        .await;
    page.ok(
        json!({"method":"user_move_issue","project":folder,"number":2,
        "version":queued["issue"]["version"],"to":"in-progress","note":"Begin implementation",
        "assign":{"assigned":dev}}),
    )
    .await;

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
    // REQ-060: holding the right role cannot impersonate the current assignee.
    let wrong_actor = error(node.rpc(moving(&reviewer, 2, "review", None, "")).await);
    assert!(
        wrong_actor.contains("only the current assigned agent"),
        "{wrong_actor}"
    );
    page.ok(json!({"method":"assign_role","session_id":dev,"role":"project-manager"}))
        .await;
    shown(node.rpc(assign(&dev, 2, &reviewer, None)).await);
    page.ok(json!({"method":"assign_role","session_id":dev,"role":"developer"}))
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
    for to in ["doing", "review"] {
        let current = page
            .ok(json!({"method":"issue","project":folder,"number":1}))
            .await;
        let version = current["issue"]["version"].clone();
        let moved = page
            .ok(
                json!({"method": "user_move_issue", "project": folder, "number": 1,
                "version": version, "to": to, "note": "by the user", "assign":{"assigned":dev}}),
            )
            .await;
        assert_eq!(moved["issue"]["state"], to, "{moved}");
    }
    let current = page
        .ok(json!({"method":"issue","project":folder,"number":1}))
        .await;
    let (_, needs) = page
        .call(
            json!({"method": "user_move_issue", "project": folder, "number": 1,
            "version": current["issue"]["version"], "to": "done", "note": "ship", "result": "pass"}),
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

/* REQ-060: current assignment remains compatible with optional playbook operations. */
fn assign(sender: &str, number: u32, reviewer: &str, next_step: Option<&str>) -> Request {
    Request::UpdateIssue {
        playbook: None,
        sender: sender.into(),
        number,
        title: None,
        criteria: None,
        assigned: (!reviewer.is_empty() || next_step.is_none()).then(|| reviewer.to_owned()),
        next_step: next_step.map(str::to_owned),
        blocker: None,
        waits_for: None,
        requirements: None,
        priority: None,
        note: "assign".into(),
        release: None,
    }
}

/* REQ-048: AC-16, AC-18, AC-19, AC-21 (A-1): with a rule on `review`
(reviewer, role reviewer), a session's move into it is refused naming the
state, field and reason while the reviewer is unset or holds no role, and
leaves the issue unchanged; it succeeds once a live session acting as
reviewer is assigned; the user's moves are bound too; in `review`, clearing
the reviewer or setting one without the role is refused, other edits are
not; the workflow, show_issue and the board carry the rules and the
release mark, and the board the live sessions with their roles; the
user's page move can assign the reviewer with the move (D-11). */
#[tokio::test]
async fn assignment_rules_bind_moves_and_edits() {
    let mut node = Node::new("r", None);
    let folder: PathBuf = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-wr-")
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
    let (_dev_inbox, dev_path) = bind("dev.sock");
    let (_rev_inbox, rev_path) = bind("rev.sock");
    let reviewer_process = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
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
    node.start().await;
    for id in [&dev, &reviewer] {
        eventually("the session", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;
    page.ok(json!({"method": "assign_role", "session_id": reviewer, "role": "reviewer"}))
        .await;

    // REQ-060: defaults have explicit roles; this project tests a custom review rule.
    let read = page
        .ok(json!({"method": "workflow", "project": folder}))
        .await;
    let mut workflow = read["workflow"].clone();
    assert_eq!(workflow["states"][5]["id"], "released");
    assert_eq!(workflow["states"][5]["release"], true);
    assert_eq!(workflow["states"][0]["rules"][0]["field"], "assigned");
    clear_phase_rules(&mut workflow);
    let rule = json!([{"field": "assigned", "roles": ["reviewer"]}]);
    workflow["states"][2]["rules"] = rule.clone();
    let saved = page
        .ok(
            json!({"method": "user_save_workflow", "project": folder, "version": 0,
            "workflow": workflow}),
        )
        .await;
    assert_eq!(saved["workflow"]["states"][2]["rules"], rule);

    shown(node.rpc(create(&dev, "Ruled")).await);
    shown(node.rpc(create(&dev, "By the user")).await);
    delivery_project(&page, &folder, &dev).await;
    for number in [1, 2] {
        let request: Request =
            serde_json::from_value(json!({"method":"update_issue", "sender":dev,
            "number":number,"assigned":dev,"release":"1.0.0","note":"Assign current work"}))
            .unwrap();
        shown(node.rpc(request).await);
    }

    shown(node.rpc(moving(&dev, 1, "in-progress", None, "")).await);
    let before = shown(
        node.rpc(Request::ShowIssue {
            sender: dev.clone(),
            number: 1,
        })
        .await,
    );
    assert_eq!(before["moves"][0]["to"], "review");
    assert_eq!(before["moves"][0]["rules"], rule, "{before}");

    // REQ-060: unassignment queues the current phase and prevents execution.
    shown(node.rpc(assign(&dev, 1, "", None)).await);
    let unset = error(node.rpc(moving(&dev, 1, "review", None, "")).await);
    assert!(unset.contains("only the current assigned agent"), "{unset}");
    shown(node.rpc(assign(&dev, 1, &dev, None)).await);
    let before_completion = shown(
        node.rpc(Request::ShowIssue {
            sender: dev.clone(),
            number: 1,
        })
        .await,
    );
    assert_eq!(before_completion["state"], "in-progress");
    assert_eq!(
        before_completion["version"],
        before["version"].as_u64().unwrap() + 2
    );
    // Finishing the owned phase does not pretend the PM has the next reviewer role.
    let queued_review = shown(node.rpc(moving(&dev, 1, "review", None, "")).await);
    assert_eq!(queued_review["state"], "review");
    assert!(queued_review.get("assigned").is_none_or(Value::is_null));
    let wrong_role = error(node.rpc(assign(&dev, 1, &dev, None)).await);
    assert!(
        wrong_role.contains("holds role project-manager, needs one of reviewer"),
        "{wrong_role}"
    );
    shown(node.rpc(assign(&dev, 1, &reviewer, None)).await);
    let wrong_actor = error(
        node.rpc(moving(&dev, 1, "fix", Some("not_pass"), "Needs changes"))
            .await,
    );
    assert!(
        wrong_actor.contains("only the current assigned agent"),
        "{wrong_actor}"
    );
    let cleared = shown(node.rpc(assign(&dev, 1, "", None)).await);
    assert_eq!(cleared["state"], "review");
    assert!(cleared.get("assigned").is_none_or(Value::is_null));
    let cannot_execute = error(
        node.rpc(moving(
            &reviewer,
            1,
            "fix",
            Some("not_pass"),
            "Needs changes",
        ))
        .await,
    );
    assert!(
        cannot_execute.contains("only the current assigned agent"),
        "{cannot_execute}"
    );
    shown(node.rpc(assign(&dev, 1, &reviewer, None)).await);
    let next = shown(node.rpc(assign(&dev, 1, "", Some("read the diff"))).await);
    assert_eq!(
        (next["assigned"].clone(), next["next_step"].clone()),
        (json!(reviewer), json!("read the diff"))
    );

    // #1 leaves the reviewer's hands, so it may review #2 (REQ-043 A-2 W-8).
    shown(node.rpc(moving(&dev, 1, "closed", None, "")).await);

    // AC-18: the user's moves are bound too.
    let queued = page
        .ok(json!({"method":"issue","project":folder,"number":2}))
        .await;
    let moved = page
        .ok(
            json!({"method": "user_move_issue", "project": folder, "number": 2,
            "version": queued["issue"]["version"], "to": "in-progress", "note": "start"}),
        )
        .await;
    assert_eq!(moved["issue"]["state"], "in-progress");
    shown(node.rpc(assign(&dev, 2, "", None)).await);
    let queued = page
        .ok(json!({"method":"issue","project":folder,"number":2}))
        .await;
    let (_, refused) = page
        .call(
            json!({"method": "user_move_issue", "project": folder, "number": 2,
            "version": queued["issue"]["version"], "to": "review", "note": "look", "assign":{"assigned":dev}}),
        )
        .await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("holds role project-manager, needs one of reviewer"),
        "{refused}"
    );

    let unchanged = page
        .ok(json!({"method":"issue","project":folder,"number":2}))
        .await;
    assert_eq!(unchanged["issue"]["state"], queued["issue"]["state"]);
    assert_eq!(unchanged["issue"]["version"], queued["issue"]["version"]);
    // D-11: the user assigns the reviewer with the move, in one change.
    let assigned = page
        .ok(
            json!({"method": "user_move_issue", "project": folder, "number": 2,
            "version": queued["issue"]["version"], "to": "review", "note": "look",
            "assign": {"assigned": reviewer}}),
        )
        .await;
    assert_eq!(
        (
            assigned["issue"]["state"].clone(),
            assigned["issue"]["assigned"].clone()
        ),
        (json!("review"), json!(reviewer))
    );
    assert_eq!(
        assigned["issue"]["version"].as_u64().unwrap(),
        queued["issue"]["version"].as_u64().unwrap() + 2
    );

    // AC-21: the board's lanes carry the rules and the release mark, and
    // its roster the sessions the rules see.
    let board = page
        .ok(json!({"method": "issues", "project": folder}))
        .await;
    assert_eq!(board["states"][2]["rules"], rule);
    assert_eq!(board["states"][5]["release"], true);
    let roster = board["roster"].as_array().unwrap();
    assert_eq!(roster.len(), 2);
    for (name, role) in [(DEV, "project-manager"), (REVIEWER, "reviewer")] {
        assert!(
            roster
                .iter()
                .any(|entry| entry["name"] == name && entry["role"] == role),
            "{roster:?}"
        );
    }
    node.stop().await;
    drop(reviewer_process);
}

/* REQ-060: real admin/control boundaries persist delivery, reject wrong-agent
claims and old attempts, preserve approval holds, and address handoffs once. */
#[tokio::test]
async fn delivery_claims_are_exact_and_survive_restart() {
    let mut node = Node::new("delivery", None);
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-delivery-")
        .tempdir_in("/tmp")
        .unwrap();
    fs::set_permissions(sockets.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let dev_path = sockets.path().join("dev.sock");
    let reviewer_path = sockets.path().join("reviewer.sock");
    let _dev_inbox = UnixListener::bind(&dev_path).unwrap();
    let _reviewer_inbox = UnixListener::bind(&reviewer_path).unwrap();
    for path in [&dev_path, &reviewer_path] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let peer = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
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
        "reviewer.json",
        peer.id().unwrap(),
        REVIEWER,
        &folder,
        &reviewer_path,
    );
    node.start().await;
    for id in [&dev, &reviewer] {
        eventually("delivery session", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;
    delivery_project(&page, &folder, &dev).await;
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    clear_phase_rules(&mut workflow);
    workflow["delivery"] = json!([
        {"id":"build","label":"Build","state":"in-progress","assignee":"assigned"},
        {"id":"inspect","label":"Inspect","state":"review","assignee":"assigned"}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let other = node.home.path().join("work/other-project");
    fs::create_dir_all(&other).unwrap();
    let unchanged = page.ok(json!({"method":"workflow","project":other})).await;
    assert_eq!(unchanged["default"], true);
    assert!(unchanged["workflow"].get("delivery").is_none());
    let creating = create_delivery(&dev, "Delivery", Some(&dev));
    let issue = shown(node.rpc(creating).await);
    let number = issue["number"].as_u64().unwrap() as u32;
    let issue = shown(
        node.rpc(moving(&dev, number, "in-progress", None, ""))
            .await,
    );
    let update = |sender: &str, operation: Value| {
        serde_json::from_value::<Request>(json!({
        "method":"update_issue","sender":sender,"number":number,"playbook":operation,"note":"delivery verification"
    })).unwrap()
    };
    let issue=shown(node.rpc(update(&dev,json!({"action":"set_revision","revision":"source-a","expected_version":issue["playbook"]["version"]}))).await);
    let claim = json!({"action":"start","step":"build","expected_version":issue["playbook"]["version"],
        "generation":issue["playbook"]["generation"],"configuration_version":issue["playbook"]["configuration_version"],
        "source_revision":"source-a","target_session_id":dev});
    assert!(error(node.rpc(update(&reviewer, claim.clone())).await).contains("assigned"));
    let running = shown(node.rpc(update(&dev, claim)).await);
    let attempt = running["playbook"]["steps"][0]["execution"]["attempt_version"].clone();
    let held=shown(node.rpc(update(&dev,json!({"action":"block","step":"build","attempt_version":attempt,
        "kind":"approval","reason":"Need user decision","expected_version":running["playbook"]["version"]}))).await);
    let held=shown(node.rpc(update(&dev,json!({"action":"set_revision","revision":"source-b","expected_version":held["playbook"]["version"]}))).await);
    assert!(held["playbook"]["steps"][0]["approval_hold"].is_string());
    assert!(held["ready_steps"].as_array().is_none_or(|a| a.is_empty()));
    node.stop().await;
    node.start().await;
    eventually("restarted delivery session", async || {
        is_live(&node, &dev).await.then_some(())
    })
    .await;
    let saved = shown(
        node.rpc(Request::ShowIssue {
            sender: dev.clone(),
            number,
        })
        .await,
    );
    assert_eq!(saved["playbook"], held["playbook"]);
    let page = AdminPage::open(&node).await;
    let release=page.ok(json!({"method":"user_update_playbook","project":folder,"number":number,
        "operation":{"action":"release_hold","step":"build","expected_version":saved["playbook"]["version"]},"note":"User releases hold"})).await;
    let version = &release["issue"]["playbook"]["version"];
    let released = if version.is_null() {
        &release
    } else {
        &release["issue"]
    };
    let operation = json!({"action":"start","step":"build","expected_version":released["playbook"]["version"],
        "generation":released["playbook"]["generation"],"configuration_version":released["playbook"]["configuration_version"],
        "source_revision":"source-b","target_session_id":dev});
    let running = shown(node.rpc(update(&dev, operation)).await);
    let current_attempt = running["playbook"]["steps"][0]["execution"]["attempt_version"].clone();
    let complete = |attempt: Value| {
        json!({"action":"complete","step":"build","attempt_version":attempt,
        "source_revision":"source-b","expected_version":running["playbook"]["version"],"result":"pass","evidence":"Verified build"})
    };
    assert!(error(node.rpc(update(&dev, complete(attempt))).await).contains("attempt"));
    let done = shown(node.rpc(update(&dev, complete(current_attempt))).await);
    assert!(done["ready_steps"].as_array().is_none_or(Vec::is_empty));
    let moved = page
        .ok(
            json!({"method":"user_move_issue","project":folder,"number":number,
        "version":done["version"],"to":"review","note":"Independent inspection",
        "assign":{"assigned":reviewer}}),
        )
        .await;
    let next = &moved["issue"];
    assert_eq!(next["ready_steps"], json!(["inspect"]));
    let handoffs = next["handoffs"].as_array().unwrap();
    assert_eq!(
        handoffs.len(),
        2,
        "user resumption and phase handoff are distinct intents"
    );
    let resumed = handoffs.iter().find(|h| h["step"] == "build").unwrap();
    assert_eq!(resumed["sender"], "user");
    assert_eq!(resumed["target"], dev);
    let successor = handoffs.iter().find(|h| h["step"] == "inspect").unwrap();
    assert_eq!(successor["sender"], "user");
    assert_eq!(successor["target"], reviewer);
    assert_eq!(successor["generation"], next["playbook"]["generation"]);
    eventually("one addressed phase handoff", async || {
        let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
            return None;
        };
        let handoffs: Vec<_> = messages
            .iter()
            .filter(|m| m.recipient.to_string() == reviewer)
            .collect();
        if handoffs.is_empty() {
            return None;
        }
        assert_eq!(handoffs.len(), 1, "pipeline must not broadcast");
        assert_eq!(
            handoffs[0].sender.provider,
            session_bridge::domain::Provider::Bridge
        );
        Some(())
    })
    .await;
    let forbidden:Request=serde_json::from_value(json!({"method":"user_update_playbook","project":folder,"number":number,
        "operation":{"action":"release_hold","step":"build","expected_version":0},"note":"Forbidden socket admin"})).unwrap();
    assert!(error(node.rpc(forbidden).await).contains("admin"));
    node.stop().await;
}

/* REQ-060: approval holds remain authoritative for arbitrary valid revisions
and reasons across evidence invalidation and serialization. */
proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(64))]
    #[test]
    fn revision_reset_preserves_approval_hold(revision in "[a-z][a-z0-9]{0,20}", reason in "[a-zA-Z0-9 ]{1,40}") {
        use session_bridge::delivery::{self, Action, Actor, BlockerKind, Context, Operation};
        use session_bridge::workflow::{AssigneeField, StateId};
        let mut config=session_bridge::workflow::default_workflow();
        config.delivery.push(delivery::Step {
            id:"check".into(),label:"Check".into(),state:StateId::parse("in-progress").unwrap(),
            roles:Vec::new(),depends_on:Vec::new(),required:true,independent_of_owner:false,assignee:AssigneeField::Assigned,
        });
        let context=Context {
            actor:Actor::Session{id:"claude:dev".into(),name:"dev".into(),roles:Vec::new()},
            state:StateId::parse("in-progress").unwrap(),owner_session:Some("claude:dev".into()),
            assignees:std::collections::BTreeMap::from([(AssigneeField::Assigned,"claude:dev".into())]),can_work:true,
        };
        let book=delivery::initialize(config,1,0);
        let book=delivery::apply(&book,&Operation{expected_version:0,action:Action::SetRevision{revision:revision.clone()}},&context,"bind",1).unwrap();
        let reason=format!("Approval: {reason}");
        let held=delivery::apply(&book,&Operation{expected_version:book.version,action:Action::Block{step:"check".into(),attempt_version:None,kind:BlockerKind::Approval,reason:reason.clone()}},&context,"hold",2).unwrap();
        let changed=delivery::apply(&held,&Operation{expected_version:held.version,action:Action::SetRevision{revision:format!("next-{revision}")}},&context,"change",3).unwrap();
        let restored:delivery::Playbook=serde_json::from_slice(&serde_json::to_vec(&changed).unwrap()).unwrap();
        proptest::prop_assert_eq!(restored.steps[0].approval_hold.as_ref(),Some(&reason));
        proptest::prop_assert!(delivery::ready_steps(&restored,&context.state).is_empty());
        proptest::prop_assert_eq!(restored,changed);
    }
}

/* REQ-060: a durable, definitely-unsent handoff survives sender exit and daemon
restart, retains its registered sender identity, and creates exactly one receipt. */
#[tokio::test]
async fn pending_handoff_survives_sender_exit_and_restart() {
    use session_bridge::delivery::{Action, Actor, Context, Operation};
    use session_bridge::issues::store::IssueStore;
    use session_bridge::workflow::AssigneeField;
    use std::collections::BTreeMap;

    let mut node = Node::new("delivery-ended-sender", None);
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-ended-sender-")
        .tempdir_in("/tmp")
        .unwrap();
    fs::set_permissions(sockets.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let sender_path = sockets.path().join("sender.sock");
    let target_path = sockets.path().join("target.sock");
    let _sender_inbox = UnixListener::bind(&sender_path).unwrap();
    let _target_inbox = UnixListener::bind(&target_path).unwrap();
    for path in [&sender_path, &target_path] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut sender_process = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let sender = record(
        &node,
        "sender.json",
        sender_process.id().unwrap(),
        DEV,
        &folder,
        &sender_path,
    );
    let target = record(
        &node,
        "target.json",
        std::process::id(),
        REVIEWER,
        &folder,
        &target_path,
    );
    node.start().await;
    for id in [&sender, &target] {
        eventually("registered pipeline peer", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;
    delivery_project(&page, &folder, &sender).await;
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    clear_phase_rules(&mut workflow);
    workflow["delivery"] = json!([
        {"id":"inspect","label":"Inspect","state":"defined","assignee":"assigned","required":false}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let request = create_delivery(&sender, "Durable handoff from ended sender", None);
    let issue = shown(node.rpc(request).await);
    let number = u32::try_from(issue["number"].as_u64().unwrap()).unwrap();
    assert!(issue["playbook"]["source_revision"].is_null());
    assert!(
        issue
            .get("handoffs")
            .is_none_or(|value| { value.as_array().is_some_and(Vec::is_empty) })
    );
    node.stop().await;

    let known: BTreeMap<String, session_bridge::discovery::Session> =
        session_bridge::store::read_json(&node.data().join("sessions.json")).unwrap();
    assert!(
        known.contains_key(&sender),
        "sender identity must be durable before exit"
    );
    // Commit the pending intent while the daemon is stopped: dispatch cannot race setup.
    let project = session_bridge::project_store::project_dir(&node.data(), &folder).unwrap();
    let mut store = IssueStore::open(&project).unwrap();
    let saved = store.get(number).unwrap();
    let book = store.playbook(number).unwrap();
    let context = Context {
        actor: Actor::Admin,
        state: saved.state.clone(),
        owner_session: None,
        assignees: BTreeMap::new(),
        can_work: true,
    };
    store
        .update_playbook(
            number,
            &Operation {
                expected_version: book.version,
                action: Action::SetRevision {
                    revision: "ended-sender-source".into(),
                },
            },
            &context,
            "Persist handoff before sender exits",
            10,
        )
        .unwrap();
    let roster = session_bridge::issues::Roster::new([
        (sender.clone(), Some("project-manager".into())),
        (target.clone(), Some("reviewer".into())),
    ]);
    store
        .edit_in_with_delivery(
            number,
            session_bridge::issues::fields::Edit {
                assigned: Some(Some(target.clone())),
                note: "Assign successor".into(),
                ..Default::default()
            },
            session_bridge::issues::Who::Session(sender.clone()),
            11,
            &roster,
            &|issue| Context {
                actor: Actor::Session {
                    id: sender.clone(),
                    name: DEV.into(),
                    roles: vec!["project-manager".into()],
                },
                state: issue.state.clone(),
                owner_session: None,
                assignees: BTreeMap::from([(AssigneeField::Assigned, target.clone())]),
                can_work: true,
            },
        )
        .unwrap();
    let pending = store.pending_handoffs().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].sender, sender);
    assert_eq!(pending[0].target, target);
    drop(store);
    sender_process.kill().await.unwrap();
    sender_process.wait().await.unwrap();
    fs::remove_file(node.home.path().join(".claude/sessions/sender.json")).unwrap();

    node.start().await;
    eventually("live successor after restart", async || {
        is_live(&node, &target).await.then_some(())
    })
    .await;
    assert!(!is_live(&node, &sender).await, "source process has ended");
    let receipt = eventually("pending handoff from ended sender", async || {
        let current = shown(
            node.rpc(Request::ShowIssue {
                sender: target.clone(),
                number,
            })
            .await,
        );
        let handoffs = current["handoffs"].as_array().unwrap();
        let active: Vec<_> = handoffs
            .iter()
            .filter(|h| h["state"] != "superseded")
            .collect();
        assert_eq!(active.len(), 1, "handoff intent must not duplicate");
        assert_eq!(active[0]["sender"], sender);
        if active[0]["state"] != "sent" {
            return None;
        }
        Some(active[0]["message_id"].as_str().unwrap().to_owned())
    })
    .await;
    async fn check_receipt(node: &Node, sender: &str, target: &str, receipt: &str) {
        let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
            panic!("expected bridge status");
        };
        let sent: Vec<_> = messages
            .iter()
            .filter(|m| m.sender.to_string() == sender)
            .collect();
        assert_eq!(sent.len(), 1, "pipeline sends once, never broadcasts");
        assert_eq!(sent[0].recipient.to_string(), target);
        assert_eq!(sent[0].message_id.to_string(), receipt);
    }
    check_receipt(&node, &sender, &target, &receipt).await;
    node.stop().await;
    node.start().await;
    check_receipt(&node, &sender, &target, &receipt).await;
    node.stop().await;
}

/* REQ-060: authenticated user approval release resumes the pipeline with one
machine-origin, exact-target notice, without another agent mutation or restart resend. */
#[tokio::test]
async fn admin_release_hold_notifies_assigned_agent_once() {
    use session_bridge::delivery::{Action, Actor, BlockerKind, Context, Operation};
    use session_bridge::issues::store::IssueStore;
    use session_bridge::workflow::AssigneeField;
    use std::collections::BTreeMap;

    let mut node = Node::new("delivery-user-resume", None);
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-user-resume-")
        .tempdir_in("/tmp")
        .unwrap();
    let private = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&private).unwrap();
    let target_path = private.join("target.sock");
    let target_inbox = UnixListener::bind(&target_path).unwrap();
    fs::set_permissions(&target_path, fs::Permissions::from_mode(0o600)).unwrap();
    let other_folder = node.home.path().join("work/other");
    fs::create_dir_all(&other_folder).unwrap();
    let other_path = private.join("other.sock");
    let _other_inbox = UnixListener::bind(&other_path).unwrap();
    fs::set_permissions(&other_path, fs::Permissions::from_mode(0o600)).unwrap();
    let other = record(
        &node,
        "other.json",
        std::process::id(),
        "other-agent",
        &other_folder,
        &other_path,
    );
    let target = record(
        &node,
        "target.json",
        std::process::id(),
        DEV,
        &folder,
        &target_path,
    );
    node.start().await;
    eventually("assigned agent", async || {
        is_live(&node, &target).await.then_some(())
    })
    .await;
    let page = AdminPage::open(&node).await;
    delivery_project(&page, &folder, &target).await;
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    clear_phase_rules(&mut workflow);
    workflow["delivery"] = json!([
        {"id":"inspect","label":"Inspect","state":"defined","assignee":"assigned","required":false}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let issue = shown(
        node.rpc(create_delivery(
            &target,
            "User resumes delivery",
            Some(&target),
        ))
        .await,
    );
    let number = u32::try_from(issue["number"].as_u64().unwrap()).unwrap();
    node.stop().await;

    // Seed the held state while dispatch is stopped; no prior notification can race it.
    let project = session_bridge::project_store::project_dir(&node.data(), &folder).unwrap();
    let mut store = IssueStore::open(&project).unwrap();
    let saved = store.get(number).unwrap();
    let context = Context {
        actor: Actor::Session {
            id: target.clone(),
            name: DEV.into(),
            roles: Vec::new(),
        },
        state: saved.state,
        owner_session: Some(target.clone()),
        assignees: BTreeMap::from([(AssigneeField::Assigned, target.clone())]),
        can_work: true,
    };
    let book = store.playbook(number).unwrap();
    store
        .update_playbook(
            number,
            &Operation {
                expected_version: book.version,
                action: Action::SetRevision {
                    revision: "approval-source".into(),
                },
            },
            &context,
            "Bind held work",
            10,
        )
        .unwrap();
    let book = store.playbook(number).unwrap();
    store
        .update_playbook(
            number,
            &Operation {
                expected_version: book.version,
                action: Action::Block {
                    step: "inspect".into(),
                    attempt_version: None,
                    kind: BlockerKind::Approval,
                    reason: "User decision required".into(),
                },
            },
            &context,
            "Hold for user",
            11,
        )
        .unwrap();
    let held = store.playbook(number).unwrap();
    assert!(held.steps[0].approval_hold.is_some());
    assert!(
        store.handoffs(number).unwrap().is_empty(),
        "no self-notification"
    );
    drop(store);

    node.start().await;
    eventually("assigned agent after restart", async || {
        is_live(&node, &target).await.then_some(())
    })
    .await;
    let page = AdminPage::open(&node).await;
    page.ok(json!({
        "method":"user_update_playbook","project":folder,"number":number,
        "operation":{"action":"release_hold","step":"inspect","expected_version":held.version},
        "note":"User approves resumption"
    }))
    .await;

    // Reads only after approval: no agent operation can trigger the missing handoff.
    let receipt = eventually("user-origin approval resumption notice", async || {
        let current = shown(
            node.rpc(Request::ShowIssue {
                sender: target.clone(),
                number,
            })
            .await,
        );
        assert!(current["playbook"]["steps"][0]["approval_hold"].is_null());
        assert_eq!(current["ready_steps"], json!(["inspect"]));
        let handoffs = current.get("handoffs")?.as_array().unwrap();
        assert_eq!(
            handoffs.len(),
            1,
            "one user action creates one targeted intent"
        );
        assert_eq!(handoffs[0]["sender"], "user");
        assert_eq!(handoffs[0]["target"], target);
        if handoffs[0]["state"] != "sent" {
            return None;
        }
        Some(handoffs[0]["message_id"].as_str().unwrap().to_owned())
    })
    .await;
    async fn verify_machine_receipt(node: &Node, target: &str, receipt: &str) {
        let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
            panic!("expected bridge status");
        };
        assert_eq!(
            messages.len(),
            2,
            "one role notice and one handoff, no broadcast"
        );
        let handoff = messages
            .iter()
            .find(|m| m.message_id.to_string() == receipt)
            .unwrap();
        assert!(handoff.sender.to_string().starts_with("bridge:"));
        assert_eq!(handoff.recipient.to_string(), target);
    }
    // REQ-059: a generated recovery notification is not user-authored text.
    let rendered = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let (mut socket, _) = target_inbox.accept().await.unwrap();
            let frame =
                session_bridge::transport::read_frame::<session_bridge::transport::PeerFrame>(
                    &mut socket,
                )
                .await
                .unwrap();
            if frame.msg_id.as_deref() == Some(receipt.as_str()) {
                assert_eq!(frame.uuid.as_deref(), Some(receipt.as_str()));
                break frame.message.expect("handoff content").content;
            }
        }
    })
    .await
    .expect("native recovery notification");
    assert!(
        rendered.starts_with("[Automated session-bridge notification;"),
        "{rendered}"
    );
    assert!(
        rendered.contains("From: session-bridge (bridge:"),
        "{rendered}"
    );
    assert!(!rendered.contains("Message from the user"), "{rendered}");
    assert!(!rendered.contains("From: user"), "{rendered}");
    assert!(!rendered.contains("Answer the user with"), "{rendered}");
    verify_machine_receipt(&node, &target, &receipt).await;
    let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
        panic!("expected bridge status");
    };
    let machine = messages
        .iter()
        .find(|message| message.message_id.to_string() == receipt)
        .expect("exact handoff receipt")
        .sender
        .to_string();
    // REQ-059: the machine notice belongs only to its real project's channel.
    let read = |sender: String| Request::ReadChannel {
        sender,
        project: None,
        kind: Default::default(),
        session: Vec::new(),
        before: None,
        limit: None,
    };
    let Reply::Channel { project, lines, .. } = node.rpc(read(target.clone())).await else {
        panic!("expected shop read_channel");
    };
    assert_eq!(project, "shop");
    assert_eq!(lines.len(), 2, "one role notice and one handoff");
    let notices: Vec<_> = lines
        .iter()
        .filter(|line| line.sender.id == machine)
        .collect();
    assert_eq!(notices.len(), 1, "one exact machine handoff");
    assert_eq!(notices[0].project, "shop");
    assert_eq!(notices[0].recipients.len(), 1);
    assert_eq!(notices[0].recipients[0].id, target);
    assert!(
        notices[0].other_project.is_none(),
        "read_channel must not mark the same project as cross-project"
    );
    let Reply::Channel { project, lines, .. } = node.rpc(read(other.clone())).await else {
        panic!("expected other read_channel");
    };
    assert_eq!(project, "other");
    assert!(
        lines.is_empty(),
        "other project's read_channel must not see the notice"
    );
    let channel = page
        .ok(json!({"method":"channel_page","project":"shop"}))
        .await;
    let entries = channel["lines"].as_array().unwrap();
    let line = entries
        .iter()
        .find(|line| {
            line["ids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id.as_str() == Some(receipt.as_str()))
        })
        .expect("machine notice in shop channel");
    assert_eq!(line["project"], "shop");
    assert!(
        line.get("other_project").is_none(),
        "same-project notice must not be cross-project: {line}"
    );
    assert_eq!(line["sender"]["label"], "session-bridge (shop)");
    let other_channel = page
        .ok(json!({"method":"channel_page","project":"other"}))
        .await;
    assert!(
        other_channel["lines"].as_array().unwrap().is_empty(),
        "unrelated project must not see notice"
    );
    // REQ-059: the virtual notifier is a historical author, not a caller.
    assert!(matches!(
        node.rpc(read(machine.clone())).await,
        Reply::Error { .. }
    ));
    assert!(matches!(
        node.rpc(Request::List {
            sender: Some(machine.clone()),
            project: None
        })
        .await,
        Reply::Error { .. }
    ));
    assert!(matches!(
        node.rpc(Request::List {
            sender: Some(machine.clone()),
            project: Some("shop".into())
        })
        .await,
        Reply::Error { .. }
    ));
    assert!(matches!(
        node.rpc(Request::List {
            sender: None,
            project: None
        })
        .await,
        Reply::Sessions { .. }
    ));
    assert!(matches!(
        node.rpc(Request::List {
            sender: Some(target.clone()),
            project: None
        })
        .await,
        Reply::Sessions { .. }
    ));
    // REQ-059: public send cannot impersonate or address the internal notifier.
    for (sender, recipient) in [
        (machine.clone(), target.clone()),
        (target.clone(), machine.clone()),
    ] {
        assert!(matches!(
            node.rpc(Request::Send {
                sender,
                session_id: recipient,
                message: "forged notification".into(),
                project: Some(folder.to_string_lossy().into_owned()),
            })
            .await,
            Reply::Error { .. }
        ));
    }
    verify_machine_receipt(&node, &target, &receipt).await;
    node.stop().await;

    // REQ-059: a pre-fix persisted bridge record projects the same project on
    // restart, without a new notice, while its ID and canonical cwd remain.
    let known_path = node.data().join("sessions.json");
    let mut known: Value = serde_json::from_slice(&fs::read(&known_path).unwrap()).unwrap();
    assert_eq!(known[&machine]["cwd"], folder.to_string_lossy().as_ref());
    known[&machine]["project"] = json!(folder.to_string_lossy());
    fs::write(&known_path, serde_json::to_vec(&known).unwrap()).unwrap();
    node.start().await;
    verify_machine_receipt(&node, &target, &receipt).await;
    assert!(matches!(
        node.rpc(read(machine.clone())).await,
        Reply::Error { .. }
    ));
    let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
        panic!("expected bridge status after restart");
    };
    assert_eq!(
        messages
            .iter()
            .find(|message| message.message_id.to_string() == receipt)
            .expect("exact handoff receipt after restart")
            .sender
            .to_string(),
        machine,
        "bridge identity must remain stable"
    );
    let page = AdminPage::open(&node).await;
    let channel = page
        .ok(json!({"method":"channel_page","project":"shop"}))
        .await;
    let line = channel["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| {
            line["ids"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id.as_str() == Some(receipt.as_str()))
        })
        .expect("persisted machine notice in shop channel");
    assert!(
        line.get("other_project").is_none(),
        "persisted machine notice must stay in its project: {line}"
    );
    assert_eq!(line["sender"]["label"], "session-bridge (shop)");
    let Reply::Channel { project, lines, .. } = node.rpc(read(target.clone())).await else {
        panic!("expected shop read_channel after restart");
    };
    assert_eq!(project, "shop");
    assert_eq!(
        lines.len(),
        2,
        "one role notice and one handoff after restart"
    );
    let notices: Vec<_> = lines
        .iter()
        .filter(|line| line.sender.id == machine)
        .collect();
    assert_eq!(notices.len(), 1, "one exact machine handoff after restart");
    assert_eq!(notices[0].project, "shop");
    assert_eq!(notices[0].recipients.len(), 1);
    assert_eq!(notices[0].recipients[0].id, target);
    assert!(notices[0].other_project.is_none());
    let Reply::Channel { project, lines, .. } = node.rpc(read(other)).await else {
        panic!("expected other read_channel after restart");
    };
    assert_eq!(project, "other");
    assert!(lines.is_empty());
    node.stop().await;
}

/* REQ-060: unresolved routing resumes when the assigned peer returns, without
another issue/playbook mutation, and retains one exact-target receipt across restart. */
#[tokio::test]
async fn unresolved_handoff_resumes_when_assigned_peer_returns() {
    use session_bridge::delivery::{Action, Actor, Context, Operation};
    use session_bridge::issues::store::IssueStore;
    use std::collections::BTreeMap;

    let mut node = Node::new("delivery-returned-peer", None);
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-returned-peer-")
        .tempdir_in("/tmp")
        .unwrap();
    let private = sockets.path().join("inboxes");
    session_bridge::store::ensure_private_dir(&private).unwrap();
    let sender_path = private.join("sender.sock");
    let target_path = private.join("target.sock");
    let _sender_inbox = UnixListener::bind(&sender_path).unwrap();
    let _target_inbox = UnixListener::bind(&target_path).unwrap();
    for path in [&sender_path, &target_path] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let target_process = Command::new("/bin/sleep")
        .arg("300")
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let sender = record(
        &node,
        "sender.json",
        std::process::id(),
        DEV,
        &folder,
        &sender_path,
    );
    let target = record(
        &node,
        "target.json",
        target_process.id().unwrap(),
        REVIEWER,
        &folder,
        &target_path,
    );
    let target_record_path = node.home.path().join(".claude/sessions/target.json");
    let target_record = fs::read(&target_record_path).unwrap();
    node.start().await;
    for id in [&sender, &target] {
        eventually("registered pipeline peer", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;
    delivery_project(&page, &folder, &sender).await;
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    clear_phase_rules(&mut workflow);
    workflow["delivery"] = json!([
        {"id":"inspect","label":"Inspect","state":"defined","assignee":"assigned","required":false}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let request = create_delivery(&sender, "Wait for assigned successor", Some(&target));
    let issue = shown(node.rpc(request).await);
    let number = u32::try_from(issue["number"].as_u64().unwrap()).unwrap();
    node.stop().await;
    fs::remove_file(&target_record_path).unwrap();

    // The assignment remains, but this live-roster snapshot cannot resolve its recipient.
    let project = session_bridge::project_store::project_dir(&node.data(), &folder).unwrap();
    let mut store = IssueStore::open(&project).unwrap();
    let saved = store.get(number).unwrap();
    assert_eq!(saved.assigned.as_deref(), Some(target.as_str()));
    let book = store.playbook(number).unwrap();
    let context = Context {
        actor: Actor::Admin,
        state: saved.state,
        owner_session: None,
        assignees: BTreeMap::new(),
        can_work: true,
    };
    store
        .update_playbook(
            number,
            &Operation {
                expected_version: book.version,
                action: Action::SetRevision {
                    revision: "returning-peer-source".into(),
                },
            },
            &context,
            "Persist unresolved successor",
            10,
        )
        .unwrap();
    let unresolved = store.handoffs(number).unwrap();
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].state, "unresolved");
    assert!(unresolved[0].target.is_empty());
    assert_eq!(unresolved[0].sender, "user");
    let saved_playbook = store.playbook(number).unwrap();
    let saved_issue_version = store.get(number).unwrap().version();
    drop(store);

    node.start().await;
    eventually("sender after restart", async || {
        is_live(&node, &sender).await.then_some(())
    })
    .await;
    assert!(!is_live(&node, &target).await);
    let waiting = shown(
        node.rpc(Request::ShowIssue {
            sender: sender.clone(),
            number,
        })
        .await,
    );
    assert_eq!(waiting["handoffs"][0]["state"], "unresolved");

    // Restore the same peer record and PID: no new session or issue operation.
    fs::write(&target_record_path, &target_record).unwrap();
    eventually("same assigned peer returns", async || {
        is_live(&node, &target).await.then_some(())
    })
    .await;
    let receipt = eventually("resolved successor notice", async || {
        let current = shown(
            node.rpc(Request::ShowIssue {
                sender: sender.clone(),
                number,
            })
            .await,
        );
        assert_eq!(current["version"], saved_issue_version);
        assert_eq!(
            current["playbook"],
            serde_json::to_value(&saved_playbook).unwrap()
        );
        let handoffs = current.get("handoffs")?.as_array().unwrap();
        let sent: Vec<_> = handoffs.iter().filter(|h| h["state"] == "sent").collect();
        if sent.is_empty() {
            return None;
        }
        assert_eq!(
            sent.len(),
            1,
            "returning peer receives one successor notice"
        );
        assert_eq!(sent[0]["sender"], "user");
        assert_eq!(sent[0]["target"], target);
        assert!(
            handoffs
                .iter()
                .all(|h| h["state"] == "sent" || h["state"] == "superseded")
        );
        Some(sent[0]["message_id"].as_str().unwrap().to_owned())
    })
    .await;
    async fn verify_receipt(node: &Node, target: &str, receipt: &str) {
        let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
            panic!("expected bridge status");
        };
        let sent = messages;
        assert_eq!(
            sent.iter()
                .filter(
                    |message| message.sender.provider == session_bridge::domain::Provider::Bridge
                )
                .count(),
            1,
            "one machine-origin successor notice"
        );
        assert_eq!(
            sent.len(),
            2,
            "one role notice and one handoff, no broadcast or duplicate after peer recovery"
        );
        let handoff = sent
            .iter()
            .find(|m| m.message_id.to_string() == receipt)
            .unwrap();
        assert_eq!(
            handoff.sender.provider,
            session_bridge::domain::Provider::Bridge
        );
        assert_eq!(handoff.recipient.to_string(), target);
    }
    verify_receipt(&node, &target, &receipt).await;
    node.stop().await;
    node.start().await;
    verify_receipt(&node, &target, &receipt).await;
    node.stop().await;
}

/* REQ-060: a pristine home provisions the roles required by the canonical
pipeline; actual service assignment uses those defaults without save_role. */
#[tokio::test]
async fn clean_home_provisions_and_assigns_default_pipeline_roles() {
    let mut node = Node::new("clean-pipeline", None);
    assert!(!node.data().exists());
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-clean-")
        .tempdir_in("/tmp")
        .unwrap();
    fs::set_permissions(sockets.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let mut listeners = Vec::new();
    let mut processes = Vec::new();
    let mut actors = std::collections::BTreeMap::new();
    for role in ["clarify", "developer", "reviewer", "qa", "project-manager"] {
        let socket = sockets.path().join(format!("{role}.sock"));
        listeners.push(UnixListener::bind(&socket).unwrap());
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
        let process = Command::new("/bin/sleep")
            .arg("300")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let id = record(
            &node,
            &format!("{role}.json"),
            process.id().unwrap(),
            &format!("shop-{role}-1"),
            &folder,
            &socket,
        );
        processes.push(process);
        actors.insert(role, id);
    }
    node.start().await;
    for id in actors.values() {
        eventually("default phase actor", async || {
            is_live(&node, id).await.then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;
    let roles = page.ok(json!({"method":"roles"})).await;
    for role in actors.keys() {
        assert!(
            roles["roles"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == *role),
            "clean home did not provision {role}: {roles}"
        );
        page.ok(json!({"method":"assign_role","session_id":actors[role],"role":role}))
            .await;
    }
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let check = page
        .ok(json!({"method":"workflow_check","project":folder,"workflow":read["workflow"]}))
        .await;
    assert_eq!(check["errors"], json!([]), "{check}");
    page.ok(
        json!({"method":"user_create_release","project":folder,"version":"1.0.0",
        "title":"Clean pipeline","criteria":["Verified"],"note":"Plan"}),
    )
    .await;
    let manager = &actors["project-manager"];
    let issue = shown(
        node.rpc(create_delivery(
            manager,
            "Clean default flow",
            Some(&actors["clarify"]),
        ))
        .await,
    );
    let number = issue["number"].as_u64().unwrap() as u32;
    assert_eq!(issue["assigned"], actors["clarify"]);
    let before_wrong_role = page
        .ok(json!({"method":"issue","project":folder,"number":number}))
        .await;
    let wrong = node
        .rpc(moving(
            &actors["qa"],
            number,
            "in-progress",
            None,
            "Wrong phase actor",
        ))
        .await;
    let Reply::Error { message } = wrong else {
        panic!("wrong-role phase move must refuse: {wrong:?}");
    };
    assert!(
        message.contains("assigned") || message.contains("role"),
        "{message}"
    );
    let after_wrong_role = page
        .ok(json!({"method":"issue","project":folder,"number":number}))
        .await;
    assert_eq!(after_wrong_role["issue"], before_wrong_role["issue"]);
    for (actor, to, target_role, result) in [
        ("clarify", "in-progress", "developer", None),
        ("developer", "review", "reviewer", None),
        ("reviewer", "fix", "developer", Some("not_pass")),
        ("developer", "review", "reviewer", None),
        ("reviewer", "qa", "qa", Some("pass")),
        ("qa", "fix", "developer", Some("not_pass")),
        ("developer", "review", "reviewer", None),
        ("reviewer", "qa", "qa", Some("pass")),
    ] {
        let moved = shown(
            node.rpc(moving(
                &actors[actor],
                number,
                to,
                result,
                "Verified phase evidence",
            ))
            .await,
        );
        assert_eq!(moved["state"], to);
        if actor == "qa" {
            let verdict = moved["history"].as_array().unwrap().last().unwrap();
            assert_eq!(verdict["who"]["name"], actors["qa"]);
            assert_eq!(verdict["result"], "not_pass");
            assert_eq!(verdict["to"], "fix");
        }
        assert!(
            moved["assigned"].is_null(),
            "phase handback must clear assignment: {moved}"
        );
        let assigned = shown(
            node.rpc(assign(manager, number, &actors[target_role], None))
                .await,
        );
        assert_eq!(assigned["assigned"], actors[target_role]);
    }
    let frozen = shown(
        node.rpc(moving(manager, 1, "frozen", None, "Freeze verified scope"))
            .await,
    );
    assert_eq!(frozen["state"], "frozen");
    let mut publish = moving(
        manager,
        1,
        "released",
        Some("pass"),
        "Clean pipeline checked",
    );
    if let Request::MoveIssue { commit, .. } = &mut publish {
        *commit = "abcdef1".into();
    }
    let released = shown(node.rpc(publish).await);
    assert_eq!(released["state"], "released");
    let linked = page
        .ok(json!({"method":"issue","project":folder,"number":number}))
        .await;
    assert_eq!(linked["issue"]["state"], "released");
    node.stop().await;
}
