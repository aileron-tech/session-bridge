use super::fields::{self, Context, Edit};
use super::*;
use crate::workflow::{AssignRule, AssigneeField, default_workflow, states::*};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn rule(field: AssigneeField, roles: &[&str]) -> AssignRule {
    AssignRule {
        field,
        roles: roles.iter().map(|r| (*r).to_owned()).collect(),
    }
}
/// The default workflow with `rules` on `state`.
fn ruled(state: &str, rules: Vec<AssignRule>) -> Workflow {
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
    }
    let at = workflow
        .states
        .iter()
        .position(|s| s.id.as_str() == state)
        .unwrap();
    workflow.states[at].rules = rules;
    workflow
}
/// Live sessions with the role each acts in: `mono-root-1` holds root,
/// `mono-root-2` is named for root without holding it.
fn roster() -> Roster {
    Roster::new([
        ("mono-developer-1".into(), Some("developer".into())),
        ("mono-reviewer-1".into(), Some("reviewer".into())),
        ("mono-qa-1".into(), Some("qa".into())),
        ("mono-root-1".into(), Some("root".into())),
        ("mono-root-2".into(), None),
        ("mono-plain-1".into(), None),
    ])
}
/// An issue in `state`, owned by the developer, with `reviewer`.
fn issue(state: &str, reviewer: Option<&str>) -> Issue {
    let context = Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let new = fields::NewIssue {
        title: "Ruled".into(),
        criteria: vec!["works".into()],
        assigned: reviewer.map(str::to_owned),
        ..fields::NewIssue::default()
    };
    let mut issue = fields::create(1, new, &st(DEFINED), Who::User, 1, &context).unwrap();
    issue.state = st(state);
    issue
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
fn developer() -> Mover {
    Mover::new(
        Who::Session("mono-developer-1".into()),
        vec!["developer".into()],
    )
}
fn check(workflow: &Workflow, issue: &Issue, mover: &Mover, change: &Move) -> Result<(), String> {
    let roster = roster();
    check_move_in(
        workflow,
        issue,
        mover,
        change,
        &MoveContext { roster: &roster },
    )
    .map_err(|e| e.to_string())
}

/* REQ-060: finishing a phase queues an incompatible successor without preassigning
another owner; a compatible current holder may continue, and peers cannot impersonate it. */
#[test]
fn phase_completion_queues_incompatible_assignment_and_retains_compatible_holder() {
    let workflow = ruled(
        REVIEW,
        vec![rule(AssigneeField::Assigned, &["reviewer", "architect"])],
    );
    let roster = roster();
    let context = MoveContext { roster: &roster };
    let before = issue(IN_PROGRESS, Some("mono-developer-1"));
    let queued = apply_move_in(&workflow, &before, &developer(), to(REVIEW), 2, &context).unwrap();
    assert_eq!(queued.state, st(REVIEW));
    assert_eq!(queued.assigned, None);
    assert_eq!(before.assigned.as_deref(), Some("mono-developer-1"));
    let denied = check(
        &workflow,
        &issue(IN_PROGRESS, Some("mono-reviewer-1")),
        &developer(),
        &to(REVIEW),
    )
    .unwrap_err();
    assert!(
        denied.contains("only the current assigned agent"),
        "{denied}"
    );
    let reviewer = Mover::new(
        Who::Session("mono-reviewer-1".into()),
        vec!["reviewer".into()],
    );
    let retained = apply_move_in(
        &workflow,
        &issue(IN_PROGRESS, Some("mono-reviewer-1")),
        &reviewer,
        to(REVIEW),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(retained.assigned.as_deref(), Some("mono-reviewer-1"));
    let unassigned = check(
        &workflow,
        &issue(IN_PROGRESS, None),
        &developer(),
        &to(REVIEW),
    )
    .unwrap_err();
    assert!(unassigned.contains("only the current assigned agent"));
    for (name, reason) in [
        ("mono-ghost-1", "a live session of this project"),
        (
            "mono-qa-1",
            "holds role qa, needs one of reviewer, architect",
        ),
        (
            "mono-plain-1",
            "holds no role, needs one of reviewer, architect",
        ),
    ] {
        let error = assign_and_move(
            &workflow,
            &before,
            &owner(Some(name)),
            to(REVIEW),
            2,
            &context,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains(reason), "{error}");
    }
}

/* REQ-060: explicit assignment and phase execution require the declared role;
a root-looking name and an actual root role cannot bypass another role's rule. */
#[test]
fn root_meets_only_a_rule_that_lists_root() {
    let rooted = ruled(REVIEW, vec![rule(AssigneeField::Assigned, &["root"])]);
    let roster = roster();
    let context = MoveContext { roster: &roster };
    let before = issue(IN_PROGRESS, Some("mono-developer-1"));
    let assigned = assign_and_move(
        &rooted,
        &before,
        &owner(Some("mono-root-1")),
        to(REVIEW),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(assigned.assigned.as_deref(), Some("mono-root-1"));
    let pretend = assign_and_move(
        &rooted,
        &before,
        &owner(Some("mono-root-2")),
        to(REVIEW),
        2,
        &context,
    )
    .unwrap_err()
    .to_string();
    assert!(
        pretend.contains("holds no role, needs one of root"),
        "{pretend}"
    );
    let reviewers = ruled(REVIEW, vec![rule(AssigneeField::Assigned, &["reviewer"])]);
    let wrong = assign_and_move(
        &reviewers,
        &before,
        &owner(Some("mono-root-1")),
        to(REVIEW),
        2,
        &context,
    )
    .unwrap_err()
    .to_string();
    assert!(
        wrong.contains("holds role root, needs one of reviewer"),
        "{wrong}"
    );
    let return_fix = Move {
        result: Some(crate::workflow::Verdict::NotPass),
        ..to(FIX)
    };
    let root_actor = Mover::new(Who::Session("mono-root-1".into()), vec!["root".into()]);
    assert!(check(&rooted, &assigned, &root_actor, &return_fix).is_ok());
    assert!(
        check(&reviewers, &assigned, &root_actor, &return_fix)
            .unwrap_err()
            .contains("needs role: one of reviewer")
    );
}

/* REQ-060: wildcard moves and admin moves preserve queued absence; explicit admin
assignment still validates a live identity and the destination rule. */
#[test]
fn queued_absence_and_explicit_assignment_apply_on_every_transition() {
    let closing = ruled(CLOSED, vec![rule(AssigneeField::Assigned, &[])]);
    let close = Move {
        note: "dropped".into(),
        ..to(CLOSED)
    };
    let roster = roster();
    let context = MoveContext { roster: &roster };
    let empty = apply_move_in(
        &closing,
        &issue(REVIEW, None),
        &Mover::User,
        close.clone(),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(empty.assigned, None);
    let assigned = assign_and_move(
        &closing,
        &issue(REVIEW, None),
        &owner(Some("mono-plain-1")),
        close.clone(),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(assigned.assigned.as_deref(), Some("mono-plain-1"));
    assert!(
        assign_and_move(
            &closing,
            &issue(REVIEW, None),
            &owner(Some("mono-ghost-1")),
            close,
            2,
            &context
        )
        .is_err()
    );
    let reviewing = ruled(REVIEW, vec![rule(AssigneeField::Assigned, &["reviewer"])]);
    let queued = apply_move_in(
        &reviewing,
        &issue(IN_PROGRESS, None),
        &Mover::User,
        to(REVIEW),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(queued.assigned, None);
    assert!(
        assign_and_move(
            &reviewing,
            &issue(IN_PROGRESS, None),
            &owner(Some("mono-plain-1")),
            to(REVIEW),
            2,
            &context
        )
        .is_err()
    );
}

/* REQ-060: clearing current assignment queues the phase and prevents agent execution;
wrong-role reassignment is refused, while unrelated edits remain available. */
#[test]
fn edits_keep_a_ruled_field_meeting_its_rule() {
    let workflow = ruled(REVIEW, vec![rule(AssigneeField::Assigned, &["reviewer"])]);
    let roster = roster();
    let context = Context {
        exists: &|_| false,
        live: &|n| roster.is_live(n),
    };
    let edit = |issue: &Issue, change: Edit| {
        fields::edit_in(issue, change, Who::User, 2, &context, &workflow, &roster)
            .map(|next| next.assigned)
            .map_err(|e| e.to_string())
    };
    let reviewed = issue(REVIEW, Some("mono-reviewer-1"));
    let reviewer = |value: Option<&str>| Edit {
        assigned: Some(value.map(str::to_owned)),
        note: "reassign".into(),
        ..Edit::default()
    };
    let queued = fields::edit_in(
        &reviewed,
        reviewer(None),
        Who::User,
        2,
        &context,
        &workflow,
        &roster,
    )
    .unwrap();
    assert_eq!(queued.assigned, None);
    assert_eq!(queued.state, reviewed.state);
    let attempt = Move {
        result: Some(crate::workflow::Verdict::NotPass),
        ..to(FIX)
    };
    let acting_reviewer = Mover::new(
        Who::Session("mono-reviewer-1".into()),
        vec!["reviewer".into()],
    );
    let denied = check(&workflow, &queued, &acting_reviewer, &attempt).unwrap_err();
    assert!(
        denied.contains("only the current assigned agent"),
        "{denied}"
    );
    assert_eq!(
        edit(&reviewed, reviewer(Some("mono-qa-1"))).unwrap_err(),
        "State review needs assigned: mono-qa-1 holds role qa, needs one of reviewer"
    );
    let other = Edit {
        next_step: Some("write the docs".into()),
        ..Edit::default()
    };
    assert_eq!(edit(&reviewed, other), Ok(Some("mono-reviewer-1".into())));
    assert_eq!(
        edit(&issue(IN_PROGRESS, Some("mono-reviewer-1")), reviewer(None)),
        Ok(None)
    );
    // An assignee that ended later is checked only when the field changes.
    let ended = issue(REVIEW, Some("mono-ghost-1"));
    let title = Edit {
        title: Some("Renamed".into()),
        ..Edit::default()
    };
    assert_eq!(edit(&ended, title), Ok(Some("mono-ghost-1".into())));
}

/// in-progress needs an owner acting as developer, review one acting as qa.
fn handover() -> Workflow {
    let mut workflow = ruled(
        IN_PROGRESS,
        vec![rule(AssigneeField::Assigned, &["developer"])],
    );
    let at = workflow
        .states
        .iter()
        .position(|s| s.id.as_str() == REVIEW)
        .unwrap();
    workflow.states[at].rules = vec![rule(AssigneeField::Assigned, &["qa"])];
    workflow
}
fn owner(name: Option<&str>) -> fields::Assignees {
    fields::Assignees {
        assigned: Some(name.map(str::to_owned)),
    }
}

/* REQ-060: AC-18, D-11 (A-1): the user's page move sets assignees with the
move: the edited issue is checked by the move alone (guard, then the target
state's rules), so a handover the current state's rule would refuse as an
edit is allowed; the edit and the move are two history entries. */
#[test]
fn a_page_move_assigns_and_moves_in_one_change() {
    let workflow = handover();
    let roster = roster();
    let context = MoveContext { roster: &roster };
    let before = issue(IN_PROGRESS, None);
    let moved = assign_and_move(
        &workflow,
        &before,
        &owner(Some("mono-qa-1")),
        to(REVIEW),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(
        (moved.state.clone(), moved.assigned.as_deref()),
        (st(REVIEW), Some("mono-qa-1"))
    );
    let added: Vec<(ChangeKind, Who, &str)> = moved.history[before.history.len()..]
        .iter()
        .map(|c| (c.kind, c.who.clone(), c.note.as_str()))
        .collect();
    assert_eq!(
        added,
        [
            (ChangeKind::Edit, Who::User, ASSIGNED_FOR_THE_MOVE),
            (ChangeKind::Move, Who::User, "next"),
        ]
    );

    // The same assignee without the move is an edit: D-12 refuses it.
    let roster_live = |n: &str| roster.is_live(n);
    let fields_context = Context {
        exists: &|_| false,
        live: &roster_live,
    };
    let edit = Edit {
        assigned: Some(Some("mono-qa-1".into())),
        ..Edit::default()
    };
    assert_eq!(
        fields::edit_in(
            &before,
            edit,
            Who::User,
            2,
            &fields_context,
            &workflow,
            &roster
        )
        .unwrap_err()
        .to_string(),
        "State in-progress needs assigned: mono-qa-1 holds role qa, needs one of developer"
    );

    // An assignee that fails the target's rule refuses the whole move.
    assert_eq!(
        assign_and_move(
            &workflow,
            &before,
            &owner(Some("mono-plain-1")),
            to(REVIEW),
            2,
            &context,
        )
        .unwrap_err()
        .to_string(),
        "State review needs assigned: mono-plain-1 holds no role, needs one of qa"
    );
    // A name that is not a live session is refused as a field.
    assert!(
        assign_and_move(
            &workflow,
            &before,
            &owner(Some("mono-ghost-1")),
            to(REVIEW),
            2,
            &context,
        )
        .is_err()
    );
    // No assignees: the move alone, one entry.
    let plain = assign_and_move(
        &ruled(REVIEW, Vec::new()),
        &before,
        &fields::Assignees::default(),
        to(REVIEW),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(plain.history.len(), before.history.len() + 1);
}

/* REQ-060: AC-18, D-11 (A-1): assignees arrive as a name (set), null
(clear) or absent (unchanged). */
#[test]
fn page_move_assignees_tell_null_from_absent() {
    let read: fields::Assignees = serde_json::from_str(r#"{"assigned": "mono-qa-1"}"#).unwrap();
    assert_eq!(read.assigned, Some(Some("mono-qa-1".into())));
    let clear: fields::Assignees = serde_json::from_str(r#"{"assigned": null}"#).unwrap();
    assert_eq!(clear.assigned, Some(None));
    assert!(
        serde_json::from_str::<fields::Assignees>("{}")
            .unwrap()
            .is_empty()
    );
    for old in ["owner", "reviewer", "qa_owner", "tester"] {
        assert!(
            serde_json::from_value::<fields::Assignees>(serde_json::json!({old: "x"})).is_err()
        );
    }
}
