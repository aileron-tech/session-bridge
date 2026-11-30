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

/* REQ-060: unscoped legacy identities are not current-author proof; neither
PM reassignment nor a new roster snapshot resolves their missing scope. */
#[test]
fn unscoped_legacy_identity_does_not_prove_current_authorship() {
    let mut issue = fixture("in-progress", "developer");
    issue.owner = Some("codex:00000000-0000-0000-0000-000000000001".into());
    assert!(!issue.independent_reviewer("claude:00000000-0000-0000-0000-000000000002"));
    issue.record_assignment(&roster(), Who::User, 2);
    assert!(!issue.independent_reviewer("developer"));
    assert!(!issue.independent_reviewer("claude:00000000-0000-0000-0000-000000000002"));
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
        Err(IssueError::UnknownAuthor { .. })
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

/* REQ-060: an unassigned legacy author is missing evidence, not positive
proof that a new reviewer is independent. History remains readable. */
#[test]
fn missing_current_author_does_not_prove_review_independence() {
    let issue = fixture("review", "claude:00000000-0000-0000-0000-000000000002");
    let preserved = issue.clone();
    assert!(!issue.independent_reviewer("claude:00000000-0000-0000-0000-000000000002"));
    assert_eq!(issue, preserved);
}

/* REQ-060: an authenticated completed developer attempt supersedes unknown
legacy authorship for future review without rewriting the legacy evidence. */
#[test]
fn completed_current_attempt_supersedes_unscoped_legacy_author() {
    let developer = "codex:00000000-0000-0000-0000-000000000001";
    let reviewer = "claude:00000000-0000-0000-0000-000000000002";
    let roster = Roster::new([
        (developer.into(), Some("developer".into())),
        (reviewer.into(), Some("reviewer".into())),
    ]);
    let mut issue = fixture("in-progress", developer);
    issue.owner = Some("unknown-legacy-developer".into());
    let next = apply_move_in(
        &default_workflow(),
        &issue,
        &Mover::new(Who::Session(developer.into()), vec!["developer".into()]),
        change("review"),
        2,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert_eq!(next.owner, issue.owner);
    assert!(next.independent_reviewer(reviewer));
    assert!(!next.independent_reviewer(developer));
}

/* REQ-060: a new developer attempt replaces the review exclusion scope;
review/QA handoffs retain it, while all old audit events remain unchanged. */
#[test]
fn prior_attempt_author_is_not_a_permanent_review_veto() {
    let first = "codex:00000000-0000-0000-0000-000000000001";
    let second = "claude:00000000-0000-0000-0000-000000000002";
    let workflow = default_workflow();
    let roster = Roster::new([
        (first.into(), Some("developer".into())),
        (second.into(), Some("developer".into())),
    ]);
    let first_work = fixture("in-progress", first);
    let reviewed = apply_move_in(
        &workflow,
        &first_work,
        &Mover::new(Who::Session(first.into()), vec!["developer".into()]),
        change("review"),
        2,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    let audit = reviewed.authorship.clone();
    let mut back = change("fix");
    back.result = Some(Verdict::NotPass);
    back.evidence = "New work is required".into();
    let mut fixed = apply_move_in(
        &workflow,
        &reviewed,
        &Mover::User,
        back,
        3,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert!(!fixed.independent_reviewer(first));
    fixed.assigned = Some(second.into());
    assert!(
        !fixed.independent_reviewer(first),
        "assignment alone proves no author"
    );
    let next = apply_move_in(
        &workflow,
        &fixed,
        &Mover::new(Who::Session(second.into()), vec!["developer".into()]),
        change("review"),
        4,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert!(next.authorship.starts_with(&audit));
    assert!(next.independent_reviewer(first));
    assert!(!next.independent_reviewer(second));
    let mut qa = change("qa");
    qa.result = Some(Verdict::Pass);
    qa.evidence = "Reviewed".into();
    let qa = apply_move_in(
        &workflow,
        &next,
        &Mover::User,
        qa,
        5,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert_eq!(qa.authorship, next.authorship);
}

/* REQ-060: repeated invalidation uses distinct durable attempt IDs even when
no issue-history event was added; earlier authors never leak into the new proof. */
#[test]
fn authorship_attempt_ids_do_not_collide_with_history_positions() {
    let first = "codex:00000000-0000-0000-0000-000000000001";
    let second = "claude:00000000-0000-0000-0000-000000000002";
    let mut issue = fixture("in-progress", first);
    let event = issue.history[0].clone();
    issue.history.push(event);
    issue.record_author(first, None);
    let old = issue.authorship.clone();
    issue.invalidate_authorship();
    issue.invalidate_authorship();
    issue.record_author(second, None);
    assert!(issue.authorship.starts_with(&old));
    assert!(issue.independent_reviewer(first));
    assert!(!issue.independent_reviewer(second));
    assert_ne!(
        issue.authorship[0].attempt,
        issue.authorship.last().unwrap().attempt
    );
}

/* REQ-060: an administrator completing a developer phase is not evidence that
its assignee performed the work; history stays readable without author proof. */
#[test]
fn admin_phase_completion_does_not_infer_developer_authorship() {
    let developer = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let reviewer = "claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let issue = fixture("in-progress", developer);
    let roster = Roster::new([(developer.into(), Some("developer".into()))]);
    let next = apply_move_in(
        &default_workflow(),
        &issue,
        &Mover::User,
        change("review"),
        2,
        &MoveContext { roster: &roster },
    )
    .unwrap();
    assert_eq!(next.state.as_str(), "review");
    assert!(next.history.starts_with(&issue.history));
    assert!(!next.independent_reviewer(reviewer));
    assert!(!next.independent_reviewer(developer));
    assert!(matches!(
        next.authorship.last().unwrap().evidence,
        authorship::Evidence::Unknown
    ));
}
