use super::*;
use crate::workflow::{AssignRule, AssigneeField, default_workflow, states::*};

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
fn roster() -> Roster {
    Roster::new([
        ("mono-developer-1".into(), Some("developer".into())),
        ("mono-qa-1".into(), Some("qa".into())),
        ("mono-plain-1".into(), None),
    ])
}
fn to(state: &str) -> Move {
    Move {
        to: st(state),
        note: "next".into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}
fn owner(name: &str) -> fields::Assignees {
    fields::Assignees {
        assigned: Some(Some(name.into())),
    }
}

/* REQ-060: AC-18, D-11 (A-1): a page move with assignees is one change: a
stale version is refused (409) before any check, an assignee that fails the
target's rule refuses the whole move with nothing written, and a move that
passes writes the edit and the move entries together. */
#[test]
fn a_page_move_with_assignees_writes_all_or_nothing() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
    }
    let review = workflow
        .states
        .iter()
        .position(|s| s.id.as_str() == REVIEW)
        .unwrap();
    workflow.states[review].rules = vec![AssignRule {
        field: AssigneeField::Assigned,
        roles: vec!["qa".into()],
    }];
    store
        .save_workflow(0, workflow, &BTreeMap::new(), 1, &|_| true)
        .unwrap();
    let version = super::release::Version::parse("1.0.0").unwrap();
    store
        .create(
            NewIssue {
                title: "Current release".into(),
                kind: super::release::Kind::Release,
                version: Some(version.clone()),
                note: "Plan handover".into(),
                ..NewIssue::default()
            },
            Who::User,
            1,
            &|_| true,
        )
        .unwrap();
    let roster = roster();
    let new = NewIssue {
        title: "Handed over".into(),
        criteria: vec!["It works".into()],
        assigned: Some("mono-developer-1".into()),
        release: Some(version),
        ..NewIssue::default()
    };
    let created = store
        .create(new, Who::User, 1, &|n| roster.is_live(n))
        .unwrap();
    let number = created.number;
    let start = store.get(number).unwrap();
    let doing = store
        .user_move_in(
            number,
            to(IN_PROGRESS),
            2,
            start.version(),
            &fields::Assignees::default(),
            &roster,
        )
        .unwrap();

    // Stale: 409, even with an assignee that would fail every check.
    let stale = store
        .user_move_in(
            number,
            to(REVIEW),
            3,
            doing.version() - 1,
            &owner("mono-ghost-1"),
            &roster,
        )
        .unwrap_err();
    assert!(
        matches!(stale, Refusal::Conflict { current, .. } if current == doing.version()),
        "{stale}"
    );
    // Fails the target's rule: nothing written.
    let refused = store
        .user_move_in(
            number,
            to(REVIEW),
            3,
            doing.version(),
            &owner("mono-plain-1"),
            &roster,
        )
        .unwrap_err();
    assert!(
        refused.to_string().contains("State review needs assigned"),
        "{refused}"
    );
    assert_eq!(store.get(number).unwrap(), doing);

    // Passes: both entries, read back.
    let moved = store
        .user_move_in(
            number,
            to(REVIEW),
            3,
            doing.version(),
            &owner("mono-qa-1"),
            &roster,
        )
        .unwrap();
    let read = store.get(number).unwrap();
    assert_eq!(read, moved);
    assert_eq!(read.version(), doing.version() + 2);
    assert_eq!(read.assigned.as_deref(), Some("mono-qa-1"));
    assert_eq!(read.state, st(REVIEW));
    let kinds: Vec<ChangeKind> = read.history[doing.version()..]
        .iter()
        .map(|c| c.kind)
        .collect();
    assert_eq!(kinds, [ChangeKind::Edit, ChangeKind::Move]);
}
