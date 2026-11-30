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
        kind: None,
        version: None,
        release: None,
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
            kind: None,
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

/* REQ-059: ordinary assignment remains compatible with optional playbook operations. */
fn assign(sender: &str, number: u32, reviewer: &str, next_step: Option<&str>) -> Request {
    Request::UpdateIssue {
        playbook: None,
        sender: sender.into(),
        number,
        title: None,
        criteria: None,
        owner: None,
        reviewer: (!reviewer.is_empty() || next_step.is_none()).then(|| reviewer.to_owned()),
        qa_owner: None,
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

    // The default marks `released` and carries no rules (AC-15, D-14).
    let read = page
        .ok(json!({"method": "workflow", "project": folder}))
        .await;
    let mut workflow = read["workflow"].clone();
    assert_eq!(workflow["states"][5]["id"], "released");
    assert_eq!(workflow["states"][5]["release"], true);
    assert!(!workflow.to_string().contains("rules"));
    let rule = json!([{"field": "reviewer", "roles": ["reviewer"]}]);
    workflow["states"][2]["rules"] = rule.clone();
    let saved = page
        .ok(
            json!({"method": "user_save_workflow", "project": folder, "version": 0,
            "workflow": workflow}),
        )
        .await;
    assert_eq!(saved["workflow"]["states"][2]["rules"], rule);

    shown(node.rpc(create(&dev, "Ruled")).await);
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

    // AC-16: unset, then a session with no role: refused, nothing changed.
    let unset = error(node.rpc(moving(&dev, 1, "review", None, "")).await);
    assert!(
        unset.ends_with("State review needs reviewer: not set"),
        "{unset}"
    );
    shown(node.rpc(assign(&dev, 1, DEV, None)).await);
    let no_role = error(node.rpc(moving(&dev, 1, "review", None, "")).await);
    assert!(
        no_role.ends_with(&format!(
            "State review needs reviewer: {DEV} holds no role, needs one of reviewer"
        )),
        "{no_role}"
    );
    let unchanged = shown(
        node.rpc(Request::ShowIssue {
            sender: dev.clone(),
            number: 1,
        })
        .await,
    );
    assert_eq!(unchanged["state"], "in-progress");
    assert_eq!(
        unchanged["version"],
        before["version"].as_u64().unwrap() + 1
    );
    shown(node.rpc(assign(&dev, 1, REVIEWER, None)).await);
    let moved = shown(node.rpc(moving(&dev, 1, "review", None, "")).await);
    assert_eq!(moved["state"], "review");

    // AC-19: in `review` the reviewer keeps meeting the rule.
    let cleared = error(node.rpc(assign(&dev, 1, "", None)).await);
    assert!(
        cleared.ends_with("State review needs reviewer: not set"),
        "{cleared}"
    );
    let other = error(node.rpc(assign(&dev, 1, DEV, None)).await);
    assert!(
        other.contains("holds no role, needs one of reviewer"),
        "{other}"
    );
    let next = shown(node.rpc(assign(&dev, 1, "", Some("read the diff"))).await);
    assert_eq!(
        (next["reviewer"].clone(), next["next_step"].clone()),
        (json!(REVIEWER), json!("read the diff"))
    );

    // #1 leaves the reviewer's hands, so it may review #2 (REQ-043 A-2 W-8).
    shown(node.rpc(moving(&dev, 1, "closed", None, "")).await);

    // AC-18: the user's moves are bound too.
    shown(node.rpc(create(&dev, "By the user")).await);
    let moved = page
        .ok(
            json!({"method": "user_move_issue", "project": folder, "number": 2,
            "version": 1, "to": "in-progress", "note": "start"}),
        )
        .await;
    assert_eq!(moved["issue"]["state"], "in-progress");
    let (_, refused) = page
        .call(
            json!({"method": "user_move_issue", "project": folder, "number": 2,
            "version": 2, "to": "review", "note": "look"}),
        )
        .await;
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .ends_with("State review needs reviewer: not set"),
        "{refused}"
    );

    // D-11: the user assigns the reviewer with the move, in one change.
    let assigned = page
        .ok(
            json!({"method": "user_move_issue", "project": folder, "number": 2,
            "version": 2, "to": "review", "note": "look",
            "assign": {"reviewer": REVIEWER}}),
        )
        .await;
    assert_eq!(
        (
            assigned["issue"]["state"].clone(),
            assigned["issue"]["reviewer"].clone()
        ),
        (json!("review"), json!(REVIEWER))
    );
    assert_eq!(assigned["issue"]["version"], 4);

    // AC-21: the board's lanes carry the rules and the release mark, and
    // its roster the sessions the rules see.
    let board = page
        .ok(json!({"method": "issues", "project": folder}))
        .await;
    assert_eq!(board["states"][2]["rules"], rule);
    assert_eq!(board["states"][5]["release"], true);
    assert_eq!(
        board["roster"],
        json!([{"name": DEV, "role": null}, {"name": REVIEWER, "role": "reviewer"}])
    );
    node.stop().await;
    drop(reviewer_process);
}

/* REQ-059: real admin/control boundaries persist delivery, reject wrong-agent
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
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    workflow["delivery"] = json!([
        {"id":"build","label":"Build","state":"in-progress","assignee":"owner"},
        {"id":"inspect","label":"Inspect","state":"in-progress","assignee":"reviewer","depends_on":["build"]}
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
    let mut creating = create(&dev, "Delivery");
    if let Request::CreateIssue { reviewer, .. } = &mut creating {
        *reviewer = Some(REVIEWER.into());
    }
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
    assert_eq!(done["ready_steps"], json!(["inspect"]));
    let handoffs = done["handoffs"].as_array().unwrap();
    assert_eq!(
        handoffs.len(),
        2,
        "user resumption and developer successor are distinct intents"
    );
    let resumed = handoffs.iter().find(|h| h["sender"] == "user").unwrap();
    assert_eq!(resumed["step"], "build");
    assert_eq!(resumed["target"], dev);
    assert_eq!(resumed["generation"], done["playbook"]["generation"]);
    let successor = handoffs.iter().find(|h| h["sender"] == dev).unwrap();
    assert_eq!(successor["step"], "inspect");
    assert_eq!(successor["target"], reviewer);
    assert_eq!(successor["generation"], done["playbook"]["generation"]);
    eventually("one addressed pipeline message", async || {
        let status = node.rpc(Request::Status).await;
        if let Reply::Status { messages, .. } = status {
            let handoffs: Vec<_> = messages
                .iter()
                .filter(|m| m.sender.to_string() == dev)
                .collect();
            if handoffs.is_empty() {
                return None;
            }
            assert_eq!(handoffs.len(), 1, "pipeline must not broadcast");
            assert_eq!(handoffs[0].recipient.to_string(), reviewer);
            return Some(());
        }
        None
    })
    .await;
    let forbidden:Request=serde_json::from_value(json!({"method":"user_update_playbook","project":folder,"number":number,
        "operation":{"action":"release_hold","step":"build","expected_version":0},"note":"Forbidden socket admin"})).unwrap();
    assert!(error(node.rpc(forbidden).await).contains("admin"));
    node.stop().await;
}

/* REQ-059: approval holds remain authoritative for arbitrary valid revisions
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
            roles:Vec::new(),depends_on:Vec::new(),required:true,independent_of_owner:false,assignee:AssigneeField::Owner,
        });
        let context=Context {
            actor:Actor::Session{id:"claude:dev".into(),name:"dev".into(),roles:Vec::new()},
            state:StateId::parse("in-progress").unwrap(),owner_session:Some("claude:dev".into()),
            assignees:std::collections::BTreeMap::from([(AssigneeField::Owner,"claude:dev".into())]),can_work:true,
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

/* REQ-059: a durable, definitely-unsent handoff survives sender exit and daemon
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
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    workflow["delivery"] = json!([
        {"id":"inspect","label":"Inspect","state":"defined","assignee":"reviewer","required":false}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let mut request = create(&sender, "Durable handoff from ended sender");
    if let Request::CreateIssue { reviewer, .. } = &mut request {
        *reviewer = Some(REVIEWER.into());
    }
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
        actor: Actor::Session {
            id: sender.clone(),
            name: DEV.into(),
            roles: Vec::new(),
        },
        state: saved.state,
        owner_session: Some(sender.clone()),
        assignees: BTreeMap::from([
            (AssigneeField::Owner, sender.clone()),
            (AssigneeField::Reviewer, target.clone()),
        ]),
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
        assert_eq!(handoffs.len(), 1, "handoff intent must not duplicate");
        if handoffs[0]["state"] != "sent" {
            return None;
        }
        Some(handoffs[0]["message_id"].as_str().unwrap().to_owned())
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

/* REQ-059: authenticated user approval release resumes the pipeline with one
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
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    workflow["delivery"] = json!([
        {"id":"inspect","label":"Inspect","state":"defined","assignee":"owner","required":false}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let issue = shown(node.rpc(create(&target, "User resumes delivery")).await);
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
        assignees: BTreeMap::from([(AssigneeField::Owner, target.clone())]),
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
        assert_eq!(messages.len(), 1, "no agent impersonation or broadcast");
        assert!(messages[0].sender.to_string().starts_with("bridge:"));
        assert_eq!(messages[0].recipient.to_string(), target);
        assert_eq!(messages[0].message_id.to_string(), receipt);
    }
    // REQ-059: a generated recovery notification is not user-authored text.
    let rendered = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let (mut socket, _) = target_inbox.accept().await.unwrap();
        session_bridge::transport::read_frame::<session_bridge::transport::PeerFrame>(&mut socket)
            .await
            .unwrap()
            .message
            .unwrap()
            .content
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
    // REQ-059: public send cannot impersonate or address the internal notifier.
    let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
        panic!("expected bridge status");
    };
    let machine = messages[0].sender.to_string();
    for (sender, recipient) in [(machine.clone(), target.clone()), (target.clone(), machine)] {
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
    node.start().await;
    verify_machine_receipt(&node, &target, &receipt).await;
    node.stop().await;
}

/* REQ-059: unresolved routing resumes when the assigned peer returns, without
another issue/playbook mutation, and retains one exact-target receipt across restart. */
#[tokio::test]
async fn unresolved_handoff_resumes_when_assigned_peer_returns() {
    use session_bridge::delivery::{Action, Actor, Context, Operation};
    use session_bridge::issues::store::IssueStore;
    use session_bridge::workflow::AssigneeField;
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
    let read = page.ok(json!({"method":"workflow","project":folder})).await;
    let mut workflow = read["workflow"].clone();
    workflow["delivery"] = json!([
        {"id":"inspect","label":"Inspect","state":"defined","assignee":"reviewer","required":false}
    ]);
    page.ok(
        json!({"method":"user_save_workflow","project":folder,"version":0,"workflow":workflow}),
    )
    .await;
    let mut request = create(&sender, "Wait for assigned successor");
    if let Request::CreateIssue { reviewer, .. } = &mut request {
        *reviewer = Some(REVIEWER.into());
    }
    let issue = shown(node.rpc(request).await);
    let number = u32::try_from(issue["number"].as_u64().unwrap()).unwrap();
    node.stop().await;
    fs::remove_file(&target_record_path).unwrap();

    // The assignment remains, but this live-roster snapshot cannot resolve its recipient.
    let project = session_bridge::project_store::project_dir(&node.data(), &folder).unwrap();
    let mut store = IssueStore::open(&project).unwrap();
    let saved = store.get(number).unwrap();
    assert_eq!(saved.reviewer.as_deref(), Some(REVIEWER));
    let book = store.playbook(number).unwrap();
    let context = Context {
        actor: Actor::Session {
            id: sender.clone(),
            name: DEV.into(),
            roles: Vec::new(),
        },
        state: saved.state,
        owner_session: Some(sender.clone()),
        assignees: BTreeMap::from([(AssigneeField::Owner, sender.clone())]),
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
    assert_eq!(unresolved[0].sender, sender);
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
        assert_eq!(sent[0]["sender"], sender);
        assert_eq!(sent[0]["target"], target);
        assert!(
            handoffs
                .iter()
                .all(|h| h["state"] == "sent" || h["state"] == "superseded")
        );
        Some(sent[0]["message_id"].as_str().unwrap().to_owned())
    })
    .await;
    async fn verify_receipt(node: &Node, sender: &str, target: &str, receipt: &str) {
        let Reply::Status { messages, .. } = node.rpc(Request::Status).await else {
            panic!("expected bridge status");
        };
        let sent: Vec<_> = messages
            .iter()
            .filter(|m| m.sender.to_string() == sender)
            .collect();
        assert_eq!(
            sent.len(),
            1,
            "no broadcast or duplicate after peer recovery"
        );
        assert_eq!(sent[0].recipient.to_string(), target);
        assert_eq!(sent[0].message_id.to_string(), receipt);
    }
    verify_receipt(&node, &sender, &target, &receipt).await;
    node.stop().await;
    node.start().await;
    verify_receipt(&node, &sender, &target, &receipt).await;
    node.stop().await;
}
