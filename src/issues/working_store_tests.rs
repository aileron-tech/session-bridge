//! REQ-043 A-2 on a real `issues.db`: the WIP limit refuses a change with
//! nothing written, for a session and for the user; the project goal.
use super::*;
use crate::workflow::{Guard, Source, StateDef, Transition, states::*};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    crate::platform::ensure_private_dir(dir.path()).unwrap();
    dir
}
const DEV: &str = "w-developer-1";
const REV: &str = "w-reviewer-1";
const PM: &str = "w-project-manager-1";
fn roster() -> Roster {
    Roster::new([
        (DEV.into(), Some("developer".into())),
        (REV.into(), Some("reviewer".into())),
        (PM.into(), Some("project-manager".into())),
    ])
}
fn go(state: &str) -> Move {
    Move {
        to: st(state),
        note: "next".into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}
fn developer() -> Mover {
    Mover::new(Who::Session(DEV.into()), vec!["developer".into()])
}
/// Issues 1..=n in `defined`, each owned by `owner`.
fn store_with(dir: &Path, owner: &str, n: u32) -> IssueStore {
    let mut store = IssueStore::open(dir).unwrap();
    let live = |name: &str| roster().is_live(name);
    for i in 1..=n {
        let new = NewIssue {
            title: format!("Task {i}"),
            criteria: vec!["works".into()],
            owner: Some(owner.into()),
            ..NewIssue::default()
        };
        store.create(new, Who::User, u64::from(i), &live).unwrap();
    }
    store
}
fn reviewer(name: &str) -> Edit {
    Edit {
        reviewer: Some(Some(name.into())),
        note: "assign".into(),
        ..Edit::default()
    }
}

/* REQ-043: AC-47 a session's move of its queued issue into in-progress
while it owns one in fix is refused naming that issue, and assigning a
reviewer of a second issue in review is refused the same way; nothing is
written. */
#[test]
fn refuses_a_second_active_issue_and_writes_nothing() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 4);
    let r = roster();
    store
        .move_issue_in(1, go(IN_PROGRESS), developer(), 10, None, &r)
        .unwrap();
    let refused = store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 11, None, &r)
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("WIP 1: w-developer-1 already works on #1 Task 1"),
        "{refused}"
    );
    let second = store.get(2).unwrap();
    assert_eq!((second.state.as_str(), second.history.len()), (DEFINED, 1));

    // #1 goes to review with the reviewer: now it waits on the reviewer,
    // and the developer may start #2 (D-B6).
    store.edit_in(1, reviewer(REV), Who::User, 12, &r).unwrap();
    store
        .move_issue_in(1, go(REVIEW), developer(), 13, None, &r)
        .unwrap();
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 14, None, &r)
        .unwrap();
    store
        .move_issue_in(2, go(REVIEW), developer(), 15, None, &r)
        .unwrap();
    let before = store.get(2).unwrap();
    let refused = store
        .edit_in(2, reviewer(REV), Who::Session(PM.into()), 16, &r)
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("WIP 1: w-reviewer-1 already works on #1 Task 1"),
        "{refused}"
    );
    assert_eq!(store.get(2).unwrap(), before, "nothing written");
}

/* REQ-043: AC-48 the user's page move is refused the same way, with
its assignees not written either (D-B8). */
#[test]
fn refuses_the_user_the_same_way() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 2);
    let r = roster();
    store
        .move_issue_in(1, go(IN_PROGRESS), Mover::User, 10, None, &r)
        .unwrap();
    let before = store.get(2).unwrap();
    let assign = fields::Assignees {
        reviewer: Some(Some(REV.into())),
        ..fields::Assignees::default()
    };
    let refused = store
        .user_move_in(2, go(IN_PROGRESS), 11, before.version(), &assign, &r)
        .unwrap_err();
    assert!(
        refused.to_string().contains("already works on #1"),
        "{refused}"
    );
    assert_eq!(store.get(2).unwrap(), before);
}

/* REQ-043: AC-47 a project-manager session is not limited. */
#[test]
fn does_not_limit_the_project_manager() {
    let dir = folder();
    let mut store = store_with(dir.path(), PM, 2);
    let r = roster();
    for n in 1..=2 {
        store
            .move_issue_in(n, go(IN_PROGRESS), Mover::User, 10, None, &r)
            .unwrap();
    }
}

/* REQ-043: AC-50, AC-52 the project goal is set trimmed, read back,
replaced and cleared; empty or over 200 characters is refused naming the
field, with the stored goal kept; markup is kept as text. */
#[test]
fn sets_and_clears_the_project_goal() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    assert_eq!(store.goal().unwrap(), None);
    assert_eq!(
        store.set_goal(Some("  Ship <b>0.7.0</b>  "), 5).unwrap(),
        Some("Ship <b>0.7.0</b>".into())
    );
    assert_eq!(store.goal().unwrap().as_deref(), Some("Ship <b>0.7.0</b>"));
    let long = "x".repeat(201);
    for bad in [long.as_str(), "   ", "two\nlines"] {
        let refused = store.set_goal(Some(bad), 6).unwrap_err().to_string();
        assert!(refused.starts_with("goal: "), "{refused}");
    }
    assert_eq!(
        store.set_goal(Some("y".repeat(200).as_str()), 7).unwrap(),
        Some("y".repeat(200))
    );
    assert_eq!(store.set_goal(None, 8).unwrap(), None);
    assert_eq!(store.goal().unwrap(), None);
    drop(store);
    let again = IssueStore::open(dir.path()).unwrap();
    assert_eq!(again.goal().unwrap(), None);
}

/* REQ-043: AC-49 (D-B12) on the store: the reviewer's NOT PASS move returns
an issue to its owner, who already works on another, and is not refused; the
owner then holds two (WIP 2) with the returned fix current, and its next
start is refused. */
#[test]
fn a_not_pass_verdict_returns_the_fix_past_the_limit() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 3);
    let r = roster();
    let reviewer_moves = Mover::new(Who::Session(REV.into()), vec!["reviewer".into()]);
    store.edit_in(1, reviewer(REV), Who::User, 9, &r).unwrap();
    for to in [IN_PROGRESS, REVIEW] {
        store
            .move_issue_in(1, go(to), developer(), 10, None, &r)
            .unwrap();
    }
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 11, None, &r)
        .unwrap();
    let verdict = Move {
        result: Some(Verdict::NotPass),
        ..go(FIX)
    };
    let returned = store
        .move_issue_in(1, verdict, reviewer_moves, 12, None, &r)
        .unwrap();
    assert_eq!(returned.state.as_str(), FIX);
    let all = store.all().unwrap();
    let workflow = store.workflow().unwrap();
    let on = working::working_on(&workflow, &all, DEV, None).unwrap();
    assert_eq!((on.number, on.wip), (1, 2));
    let refused = store
        .move_issue_in(3, go(IN_PROGRESS), developer(), 13, None, &r)
        .unwrap_err();
    assert!(
        refused.to_string().contains("WIP 1: w-developer-1"),
        "{refused}"
    );
}

/* REQ-043: AC-49 (D-B12) a workflow save that moves the issues of a removed
state into an active state of their owner is not refused; the excess shows
as WIP 2. */
#[test]
fn a_workflow_remap_may_exceed_the_limit_visibly() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 2);
    let r = roster();
    // A parked state that does not count (wip: false).
    let mut parked = crate::workflow::default_workflow();
    parked.states.insert(
        2,
        StateDef {
            id: st("parked"),
            label: "Parked".into(),
            start: false,
            open: true,
            rules: Vec::new(),
            release: false,
            wip: false,
        },
    );
    for (from, to) in [(IN_PROGRESS, "parked"), ("parked", IN_PROGRESS)] {
        parked.transitions.push(Transition {
            from: Source::State(st(from)),
            to: st(to),
            guard: Guard::default(),
        });
    }
    store
        .save_workflow(0, parked, &BTreeMap::new(), 5, &|_| true)
        .unwrap();
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 6, None, &r)
        .unwrap();
    store
        .move_issue_in(2, go("parked"), developer(), 7, None, &r)
        .unwrap();
    store
        .move_issue_in(1, go(IN_PROGRESS), developer(), 8, None, &r)
        .unwrap();
    let moves = BTreeMap::from([(st("parked"), st(FIX))]);
    store
        .save_workflow(1, crate::workflow::default_workflow(), &moves, 9, &|_| true)
        .unwrap();
    assert_eq!(store.get(2).unwrap().state.as_str(), FIX);
    let all = store.all().unwrap();
    let workflow = store.workflow().unwrap();
    assert_eq!(
        working::working_on(&workflow, &all, DEV, None).unwrap().wip,
        2
    );
}
