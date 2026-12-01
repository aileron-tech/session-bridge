//! What each session works on (REQ-043 A-2) end to end: a bridge with its
//! own home, fake Claude sessions in a real project folder, the control
//! socket and the admin page. Unix only: the sessions are Unix-socket
//! inboxes.
#![cfg(unix)]
use serde_json::{Value, json};
use session_bridge::{
    protocol::{Reply, Request},
    transport,
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, time::Duration};
use tokio::{net::UnixListener, process::Command};
use uuid::Uuid;

#[path = "lan/common.rs"]
mod common;
use common::{AdminPage, Node, eventually};

const DEV: &str = "shop-developer-1";
const REVIEWER: &str = "shop-reviewer-1";
const PM: &str = "shop-project-manager-1";
const ROOT: &str = "shop-root-1";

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
/// The listed sessions by name, as `list_sessions` gives them.
async fn listed(node: &Node) -> Vec<Value> {
    match node
        .rpc(Request::List {
            sender: None,
            project: None,
        })
        .await
    {
        Reply::Sessions { sessions, .. } => sessions
            .iter()
            .map(|s| serde_json::to_value(s).unwrap())
            .collect(),
        other => panic!("expected sessions, got {other:?}"),
    }
}
async fn session(node: &Node, name: &str) -> Value {
    listed(node)
        .await
        .into_iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not listed"))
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
/* REQ-060: one assignment and a version-string release link per issue. */
fn create(sender: &str, title: &str, assigned: &str, release: &str) -> Request {
    Request::CreateIssue {
        sender: sender.into(),
        title: title.into(),
        criteria: vec!["It works".into()],
        assigned: Some(assigned.into()),
        next_step: String::new(),
        blocker: String::new(),
        waits_for: None,
        requirements: Vec::new(),
        priority: None,
        note: String::new(),
        kind: None,
        version: None,
        release: Some(release.into()),
    }
}
fn moving(sender: &str, number: u32, to: &str) -> Request {
    Request::MoveIssue {
        sender: sender.into(),
        number,
        to: to.into(),
        note: format!("to {to}"),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}

/* REQ-060: one current holder, sequential reassignment, release-aware WIP,
queued future work, and the same working_on in listings and kickoff. Project
goal access and display retain REQ-043 AC-50 behavior. Issue #144 edits the
provisioned test roles at their current file versions. */
#[tokio::test]
async fn sessions_show_their_issue_and_hold_one_at_a_time() {
    let mut node = Node::new("w", None);
    let folder = node.home.path().join("work/shop");
    fs::create_dir_all(&folder).unwrap();
    let sockets = tempfile::Builder::new()
        .prefix("sb-wo-")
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
    let (dev_inbox, dev_path) = bind("dev.sock");
    let (_rev_inbox, rev_path) = bind("rev.sock");
    let (_pm_inbox, pm_path) = bind("pm.sock");
    let (_root_inbox, root_path) = bind("root.sock");
    let (reviewer_process, pm_process, root_process) = (sleeper(), sleeper(), sleeper());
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
    let pm = record(
        &node,
        "pm.json",
        pm_process.id().unwrap(),
        PM,
        &folder,
        &pm_path,
    );
    let root = record(
        &node,
        "root.json",
        root_process.id().unwrap(),
        ROOT,
        &folder,
        &root_path,
    );
    node.start().await;
    for name in [DEV, REVIEWER, PM, ROOT] {
        eventually("the session", async || {
            listed(&node)
                .await
                .iter()
                .any(|s| s["name"] == name)
                .then_some(())
        })
        .await;
    }
    let page = AdminPage::open(&node).await;
    let roles = page.ok(json!({"method":"roles"})).await;
    let version = roles["files"]["project-manager"]["version"]
        .as_str()
        .expect("project-manager preset has a file version");
    page.ok(
        json!({"method":"save_role","name":"project-manager","previous":"project-manager",
        "prompt":"Plan the board.","version":version}),
    )
    .await;
    page.ok(json!({"method": "assign_role", "session_id": pm, "role": "project-manager"}))
        .await;
    page.ok(json!({"method": "assign_role", "session_id": root, "role": "root"}))
        .await;

    for (id, role) in [(&dev, "developer"), (&reviewer, "reviewer")] {
        if role == "developer" {
            let version = roles["files"][role]["version"]
                .as_str()
                .expect("developer preset has a file version");
            page.ok(json!({"method":"save_role","name":role,"previous":role,
                "prompt":"Exercise current assignment.","version":version}))
                .await;
        }
        page.ok(json!({"method":"assign_role", "session_id":id, "role":role}))
            .await;
    }
    // This project queues developer assignments at defined; other phase rules stay strict.
    let mut workflow = session_bridge::workflow::default_workflow();
    workflow.states[0].rules[0].roles = vec!["developer".into()];
    // REQ-060: this scenario explicitly queues assigned work before implementation.
    workflow.states[0].wip = false;
    page.ok(json!({"method":"user_save_workflow", "project":folder,
        "version":0, "workflow":workflow}))
        .await;
    for (version, title) in [("1.0.0", "Current"), ("2.0.0", "Future")] {
        page.ok(json!({"method":"user_create_release", "project":folder,
            "version":version, "title":title, "criteria":["Delivered"], "note":"Plan"}))
            .await;
    }
    for (number, priority) in [(1, 1), (2, 2)] {
        shown(
            node.rpc(Request::UpdateIssue {
                sender: pm.clone(),
                number,
                priority: Some(priority),
                playbook: None,
                title: None,
                criteria: None,
                assigned: None,
                next_step: None,
                blocker: None,
                waits_for: None,
                requirements: None,
                note: "Order releases".into(),
                release: None,
            })
            .await,
        );
    }

    // No issues yet: the developer and reviewer show "no issue"; the
    // project manager and the root holder coordinate and do not (AC-43,
    // D-B4).
    let before = session(&node, DEV).await;
    assert_eq!(before["no_issue"], true, "{before}");
    assert!(before.get("working_on").is_none());
    assert_eq!(session(&node, REVIEWER).await["no_issue"], true);
    for coordinator in [PM, ROOT] {
        let listed = session(&node, coordinator).await;
        assert!(listed.get("no_issue").is_none(), "{listed}");
    }

    shown(node.rpc(create(&pm, "Login page", &dev, "1.0.0")).await);
    shown(node.rpc(create(&pm, "Logout page", &dev, "1.0.0")).await);
    shown(node.rpc(create(&pm, "Future page", &dev, "2.0.0")).await);
    shown(node.rpc(moving(&dev, 3, "in-progress")).await);
    let working = session(&node, DEV).await;
    assert!(working.get("no_issue").is_none(), "{working}");
    assert_eq!(
        working["working_on"],
        json!({"number": 3, "title": "Login page", "state": "in-progress",
            "field": "assigned", "others": 2, "wip": 1}),
    );
    assert!(session(&node, REVIEWER).await.get("working_on").is_none());

    // Kickoff and listings agree on the sole current holder.
    let templates = node.data().join("report-templates");
    fs::create_dir_all(&templates).unwrap();
    fs::write(
        templates.join("team-snapshot.md"),
        "## Team {project}\n\n| Who | Works on |\n|---|---|\n| {session} | {working_on} |\n",
    )
    .unwrap();
    page.ok(json!({"method": "user_send", "session_id": dev, "message": "Kick off", "team_report": true}))
        .await;
    // REQ-060: assigning the developer role precedes the kickoff in this inbox.
    let kickoff = tokio::time::timeout(Duration::from_secs(20), async {
        let (mut stream, _) = dev_inbox.accept().await.unwrap();
        let role_notice = transport::read_frame::<transport::PeerFrame>(&mut stream)
            .await
            .unwrap()
            .message
            .unwrap()
            .content;
        assert!(role_notice.contains("Your role in this workspace: developer."));
        let (mut stream, _) = dev_inbox.accept().await.unwrap();
        transport::read_frame::<transport::PeerFrame>(&mut stream)
            .await
            .unwrap()
            .message
            .unwrap()
            .content
    })
    .await
    .expect("the kickoff arrives after the role notice");
    // {session} is shown without the project prefix (REQ-031 A-1 R-3).
    let on = &session(&node, DEV).await["working_on"];
    let shown_name = DEV.strip_prefix("shop-").unwrap();
    let row = format!(
        "| {shown_name} | #{} {} |",
        on["number"],
        on["title"].as_str().unwrap()
    );
    assert!(kickoff.contains(&row), "{row} in {kickoff}");
    assert!(
        kickoff.contains("| developer-1 | #3 Login page |"),
        "{kickoff}"
    );

    // AC-47: the developer's second start is refused naming #3; nothing changes.
    let refused = error(node.rpc(moving(&dev, 4, "in-progress")).await);
    assert!(
        refused.contains("already works on #3 Login page"),
        "{refused}"
    );
    // AC-48: the user's page move is refused the same way.
    let card = page
        .ok(json!({"method": "issue", "project": folder, "number": 4}))
        .await;
    let (_, by_user) = page
        .call(
            json!({"method": "user_move_issue", "project": folder, "number": 4,
            "version": card["issue"]["version"],
            "to": "in-progress", "note": "start it"}),
        )
        .await;
    assert!(
        by_user["message"]
            .as_str()
            .is_some_and(|m| m.contains("already works on #3")),
        "{by_user}"
    );
    let still = page
        .ok(json!({"method": "issue", "project": folder, "number": 4}))
        .await;
    assert_eq!(still["issue"]["state"], "defined", "{still}");

    // AC-50: the project goal: the control socket cannot set it; the page
    // sets it, the board and working_on show it; the page clears it.
    let socket = error(
        node.rpc(Request::UserSetProjectGoal {
            project: folder.clone(),
            goal: Some("Ship it".into()),
        })
        .await,
    );
    assert_eq!(
        socket,
        "Only the user sets a project goal, on the admin page"
    );
    let (_, long) = page
        .call(
            json!({"method": "user_set_project_goal", "project": folder, "goal": "x".repeat(201)}),
        )
        .await;
    assert!(
        long["message"]
            .as_str()
            .is_some_and(|m| m.contains("goal: 1 to 200 characters")),
        "{long}"
    );
    let set = page
        .ok(json!({"method": "user_set_project_goal", "project": folder, "goal": " Ship <i>it</i> "}))
        .await;
    assert_eq!(set["goal"], "Ship <i>it</i>");
    let board = page
        .ok(json!({"method": "issues", "project": folder, "include_closed": false}))
        .await;
    assert_eq!(board["goal"], "Ship <i>it</i>");
    assert_eq!(
        session(&node, DEV).await["working_on"]["project_goal"],
        "Ship <i>it</i>"
    );
    let cleared = page
        .ok(json!({"method": "user_set_project_goal", "project": folder, "goal": null}))
        .await;
    assert_eq!(cleared["goal"], Value::Null);
    assert!(
        session(&node, DEV).await["working_on"]
            .get("project_goal")
            .is_none()
    );
    // The authenticated user changes the phase and exact assigned identity atomically.
    let card = page
        .ok(json!({"method":"issue", "project":folder, "number":3}))
        .await;
    page.ok(
        json!({"method":"user_move_issue", "project":folder, "number":3,
        "version":card["issue"]["version"], "to":"review", "note":"Independent review",
        "assign":{"assigned":reviewer}}),
    )
    .await;
    let review_work = session(&node, REVIEWER).await;
    assert_eq!(review_work["working_on"]["number"], 3);
    assert_eq!(review_work["working_on"]["field"], "assigned");
    assert_eq!(review_work["working_on"]["wip"], 1);
    let previous = session(&node, DEV).await;
    assert_eq!(previous["working_on"]["number"], 4);
    assert_eq!(previous["working_on"]["wip"], 0);
    // Remove the current-release queue item to expose future work without an active hold.
    let queued = page
        .ok(json!({"method":"issue", "project":folder, "number":4}))
        .await;
    page.ok(
        json!({"method":"user_move_issue", "project":folder, "number":4,
        "version":queued["issue"]["version"], "to":"closed", "note":"Cancelled"}),
    )
    .await;
    let future = session(&node, DEV).await;
    assert_eq!(future["working_on"]["number"], 5);
    assert_eq!(future["working_on"]["state"], "defined");
    assert_eq!(future["working_on"]["wip"], 0);
    let refused = error(node.rpc(moving(&dev, 5, "in-progress")).await);
    assert!(refused.contains("release"), "{refused}");
    assert_eq!(session(&node, DEV).await["working_on"]["wip"], 0);
    drop((reviewer_process, pm_process, root_process));
}
