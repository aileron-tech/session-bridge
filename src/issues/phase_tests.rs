use super::*;
use crate::workflow::default_workflow;

fn fixture(state: &str, assigned: &str) -> Issue {
    fields::create(
        1,
        fields::NewIssue {
            title: "Task".into(),
            criteria: vec!["done".into()],
            assigned: Some(assigned.into()),
            ..Default::default()
        },
        &StateId::parse(state).unwrap(),
        Who::User,
        1,
        &fields::Context {
            exists: &|_| false,
            live: &|_| true,
        },
    )
    .unwrap()
}
fn change(to: &str) -> Move {
    Move {
        to: StateId::parse(to).unwrap(),
        note: "phase complete".into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}
fn roster() -> Roster {
    Roster::new([
        ("clarifier".into(), Some("clarify".into())),
        ("developer".into(), Some("developer".into())),
        ("peer".into(), Some("developer".into())),
        ("reviewer".into(), Some("reviewer".into())),
    ])
}

/* REQ-060: a role-changing phase handoff queues one unassigned successor;
only the exact current assigned actor may finish the phase. */
#[test]
fn phase_completion_queues_the_next_role() {
    let workflow = default_workflow();
    let roster = roster();
    let issue = fixture("defined", "clarifier");
    let actor = Mover::new(Who::Session("clarifier".into()), vec!["clarify".into()]);
    let next = apply_move_in(
        &workflow,
        &issue,
        &actor,
        change("in-progress"),
        2,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert_eq!(next.assigned, None);
    assert_eq!(next.state.as_str(), "in-progress");
    let issue = fixture("in-progress", "developer");
    let wrong = Mover::new(Who::Session("peer".into()), vec!["developer".into()]);
    assert!(
        apply_move_in(
            &workflow,
            &issue,
            &wrong,
            change("review"),
            2,
            &MoveContext { roster: &roster }
        )
        .is_err()
    );
    let actor = Mover::new(Who::Session("developer".into()), vec!["developer".into()]);
    let next = apply_move_in(
        &workflow,
        &issue,
        &actor,
        change("review"),
        2,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert_eq!(next.assigned, None);
}

/* REQ-060: explicit admin assignment-plus-move must validate its chosen
recipient instead of silently clearing an invalid role selection. */
#[test]
fn atomic_admin_move_validates_explicit_target() {
    let workflow = default_workflow();
    let roster = roster();
    let issue = fixture("in-progress", "developer");
    let wrong = fields::Assignees {
        assigned: Some(Some("developer".into())),
    };
    assert!(
        assign_and_move(
            &workflow,
            &issue,
            &wrong,
            change("review"),
            2,
            &MoveContext { roster: &roster }
        )
        .is_err()
    );
    let right = fields::Assignees {
        assigned: Some(Some("reviewer".into())),
    };
    let next = assign_and_move(
        &workflow,
        &issue,
        &right,
        change("review"),
        2,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert_eq!(next.assigned.as_deref(), Some("reviewer"));
}

/* REQ-060: new developer assignments cannot erase a migrated developer's
self-review exclusion; unresolved legacy provenance stays conservative. */
#[test]
fn legacy_developer_cannot_review_after_new_developer_assignment() {
    let mut issue = fixture("in-progress", "developer");
    issue.owner = Some("codex:00000000-0000-0000-0000-000000000001".into());
    assert!(issue.independent_reviewer("claude:00000000-0000-0000-0000-000000000002"));
    issue.record_assignment(&roster(), Who::User, 2);
    assert!(!issue.independent_reviewer("developer"));
    assert!(issue.independent_reviewer("claude:00000000-0000-0000-0000-000000000002"));
    issue.assigned = Some("codex:00000000-0000-0000-0000-000000000001".into());
    issue.state = StateId::parse("review").unwrap();
    let review_roster = Roster::new([
        (
            "codex:00000000-0000-0000-0000-000000000001".into(),
            Some("reviewer".into()),
        ),
        ("reviewer".into(), Some("reviewer".into())),
    ]);
    issue.record_assignment(&review_roster, Who::User, 3);
    assert!(!issue.independent_reviewer("codex:00000000-0000-0000-0000-000000000001"));
    let actor = Mover::new(
        Who::Session("codex:00000000-0000-0000-0000-000000000001".into()),
        vec!["reviewer".into()],
    );
    let mut verdict = change("qa");
    verdict.result = Some(Verdict::Pass);
    verdict.evidence = "review evidence".into();
    assert!(matches!(
        check_move_in(
            &default_workflow(),
            &issue,
            &actor,
            &verdict,
            &MoveContext {
                roster: &review_roster
            },
        ),
        Err(IssueError::OwnReview { .. })
    ));
}

/* REQ-060: an unresolved legacy display name cannot be cleared by an unrelated
new developer record; no alias mapping is invented by the domain. */
#[test]
fn unresolved_legacy_developer_stays_blocked_after_new_history() {
    let mut issue = fixture("in-progress", "developer");
    issue.owner = Some("old-developer-display-name".into());
    issue.record_assignment(&roster(), Who::User, 2);
    assert!(!issue.independent_reviewer("reviewer"));
    assert!(!issue.independent_reviewer("developer"));
    assert!(!issue.independent_reviewer("old-developer-display-name"));
}
