//! REQ-060 on real issues.db: single-assignment, release-scoped WIP and atomic refusals.
use super::*;
use crate::workflow::{AssignRule, AssigneeField, Guard, Source, StateDef, Transition, states::*};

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
fn ruleless() -> Workflow {
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
        // REQ-060: this custom workflow queues assignments until work starts.
        if state.start {
            state.wip = false;
        }
    }
    workflow
}
fn store_with(dir: &Path, assigned: &str, n: u32) -> IssueStore {
    store_with_workflow(dir, assigned, n, ruleless())
}
/* REQ-060: WIP fixtures use an explicit custom workflow and release without changing default policy or ordinary IDs. */
fn store_with_workflow(dir: &Path, assigned: &str, n: u32, workflow: Workflow) -> IssueStore {
    let mut store = IssueStore::open(dir).unwrap();
    store
        .save_workflow(0, workflow, &BTreeMap::new(), 0, &|_| true)
        .unwrap();
    let card = fields::create(
        0,
        NewIssue {
            title: "Current release".into(),
            kind: Kind::Release,
            version: Some(Version::parse("0.8.0").unwrap()),
            ..NewIssue::default()
        },
        &ReleaseState::Planning.id(),
        Who::User,
        0,
        &Context {
            exists: &|_| false,
            live: &|_| true,
        },
    )
    .unwrap();
    IssueStore::write(&store.db, &card, None).unwrap();
    for i in 1..=n {
        let new = NewIssue {
            title: format!("Task {i}"),
            criteria: vec!["works".into()],
            assigned: Some(assigned.into()),
            release: Some(Version::parse("0.8.0").unwrap()),
            ..NewIssue::default()
        };
        let issue = store
            .create_in(new, Who::User, u64::from(i), &roster())
            .unwrap();
        assert_eq!(issue.number, i);
    }
    store
}
fn assign(name: &str) -> Edit {
    Edit {
        assigned: Some(Some(name.into())),
        note: "assign".into(),
        ..Edit::default()
    }
}
fn handoff(
    store: &mut IssueStore,
    number: u32,
    change: Move,
    assigned: Option<&str>,
    at: u64,
) -> Result<Issue, Refusal> {
    let before = store.get(number).unwrap();
    store.user_move_in(
        number,
        change,
        at,
        before.version(),
        &fields::Assignees {
            assigned: Some(assigned.map(str::to_owned)),
        },
        &roster(),
    )
}

/* REQ-060: a second current-release hold is refused atomically; an explicit handoff releases the developer. */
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
    handoff(&mut store, 1, go(REVIEW), Some(REV), 13).unwrap();
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 14, None, &r)
        .unwrap();
    handoff(&mut store, 2, go(REVIEW), None, 15).unwrap();
    let before = store.get(2).unwrap();
    let refused = store
        .edit_in(2, assign(REV), Who::Session(PM.into()), 16, &r)
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("WIP 1: w-reviewer-1 already works on #1 Task 1"),
        "{refused}"
    );
    assert_eq!(store.get(2).unwrap(), before, "nothing written");
}

/* REQ-060: a refused atomic page handoff writes neither its new assigned value nor its move. */
#[test]
fn refuses_the_user_the_same_way() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 2);
    let r = roster();
    store
        .move_issue_in(1, go(IN_PROGRESS), Mover::User, 10, None, &r)
        .unwrap();
    store.edit_in(2, assign(REV), Who::User, 10, &r).unwrap();
    let before = store.get(2).unwrap();
    let refused = handoff(&mut store, 2, go(IN_PROGRESS), Some(DEV), 11).unwrap_err();
    assert!(
        refused.to_string().contains("already works on #1"),
        "{refused}"
    );
    assert_eq!(store.get(2).unwrap(), before);
}

/* REQ-060: the existing coordinator WIP exemption is preserved under an explicit custom workflow. */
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

/* REQ-060: an atomic NOT PASS return to the historical developer preserves visible excess and still refuses a third start. */
#[test]
fn a_not_pass_verdict_returns_the_fix_past_the_limit() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 3);
    let r = roster();
    store
        .move_issue_in(1, go(IN_PROGRESS), developer(), 10, None, &r)
        .unwrap();
    handoff(&mut store, 1, go(REVIEW), Some(REV), 10).unwrap();
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 11, None, &r)
        .unwrap();
    let returned = handoff(
        &mut store,
        1,
        Move {
            result: Some(Verdict::NotPass),
            ..go(FIX)
        },
        Some(DEV),
        12,
    )
    .unwrap();
    assert_eq!(returned.state.as_str(), FIX);
    assert_eq!(returned.assigned.as_deref(), Some(DEV));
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

/* REQ-043: a session cannot return its own reviewed work past its WIP limit, and a refusal writes nothing. */
#[test]
fn refuses_self_verdict_return_with_an_existing_hold() {
    let dir = folder();
    let mut workflow = ruleless();
    let review = workflow
        .states
        .iter_mut()
        .find(|s| s.id.as_str() == REVIEW)
        .unwrap();
    review.wip = false;
    review.rules = vec![AssignRule {
        field: AssigneeField::Assigned,
        roles: vec!["developer".into()],
    }];
    let mut store = store_with_workflow(dir.path(), DEV, 2, workflow);
    let r = roster();
    store
        .move_issue_in(1, go(IN_PROGRESS), developer(), 10, None, &r)
        .unwrap();
    store
        .move_issue_in(1, go(REVIEW), developer(), 11, None, &r)
        .unwrap();
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 12, None, &r)
        .unwrap();
    let before = store.get(1).unwrap();
    let refused = store
        .move_issue_in(
            1,
            Move {
                result: Some(Verdict::NotPass),
                ..go(FIX)
            },
            developer(),
            13,
            None,
            &r,
        )
        .unwrap_err();
    assert!(
        refused.to_string().contains("already works on #2"),
        "{refused}"
    );
    assert_eq!(store.get(1).unwrap(), before);
}

/* REQ-043: a workflow remap preserves excess but refuses a third active hold. */
#[test]
fn a_workflow_remap_may_exceed_the_limit_visibly() {
    let dir = folder();
    let mut parked = ruleless();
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
    let mut store = store_with_workflow(dir.path(), DEV, 3, parked);
    let r = roster();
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
        .save_workflow(1, ruleless(), &moves, 9, &|_| true)
        .unwrap();
    assert_eq!(store.get(2).unwrap().state.as_str(), FIX);
    let all = store.all().unwrap();
    let workflow = store.workflow().unwrap();
    assert_eq!(
        working::working_on(&workflow, &all, DEV, None).unwrap().wip,
        2
    );
    let before = store.get(3).unwrap();
    let refused = store
        .move_issue_in(3, go(IN_PROGRESS), developer(), 10, None, &r)
        .unwrap_err();
    assert!(
        refused.to_string().contains("already works on #1"),
        "{refused}"
    );
    assert_eq!(store.get(3).unwrap(), before);
}

/* REQ-060: a persisted future-release reviewer remains assigned while current-release assignment succeeds once. */
#[test]
fn future_review_does_not_occupy_current_release_wip() {
    let dir = folder();
    let mut store = store_with(dir.path(), DEV, 3);
    let r = roster();
    store
        .create_in(
            NewIssue {
                title: "Future release".into(),
                kind: Kind::Release,
                version: Some(Version::parse("0.9.0").unwrap()),
                priority: Some(100),
                ..NewIssue::default()
            },
            Who::User,
            5,
            &r,
        )
        .unwrap();
    store
        .move_issue_in(1, go(IN_PROGRESS), developer(), 10, None, &r)
        .unwrap();
    handoff(&mut store, 1, go(REVIEW), Some(REV), 11).unwrap();
    let future = store
        .edit_in(
            1,
            Edit {
                release: Some(Some(Version::parse("0.9.0").unwrap())),
                note: "Queue for future release without clearing assignment".into(),
                ..Edit::default()
            },
            Who::User,
            12,
            &r,
        )
        .unwrap();
    let history = future.history.clone();
    store
        .move_issue_in(2, go(IN_PROGRESS), developer(), 13, None, &r)
        .unwrap();
    handoff(&mut store, 2, go(REVIEW), None, 14).unwrap();
    store
        .edit_in(2, assign(REV), Who::Session(PM.into()), 15, &r)
        .unwrap();
    store
        .move_issue_in(3, go(IN_PROGRESS), developer(), 16, None, &r)
        .unwrap();
    handoff(&mut store, 3, go(REVIEW), None, 17).unwrap();
    let before = store.get(3).unwrap();
    assert!(
        store
            .edit_in(3, assign(REV), Who::Session(PM.into()), 18, &r)
            .unwrap_err()
            .to_string()
            .contains("already works on #2")
    );
    assert_eq!(store.get(3).unwrap(), before);
    drop(store);
    let store = IssueStore::open(dir.path()).unwrap();
    let future = store.get(1).unwrap();
    assert_eq!(future.assigned.as_deref(), Some(REV));
    assert_eq!(future.history, history);
    let on =
        working::working_on(&store.workflow().unwrap(), &store.all().unwrap(), REV, None).unwrap();
    assert_eq!((on.number, on.wip, on.others), (2, 1, 1));
}
