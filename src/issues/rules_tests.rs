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
        owner: Some("mono-developer-1".into()),
        reviewer: reviewer.map(str::to_owned),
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

/* REQ-048: AC-16 (A-1): a move into a state with a rule succeeds when the
field names a live session acting in a listed role, and is refused naming
the state, field and reason when the field is unset, names a session that
is not live, or one with another role or none. */
#[test]
fn a_move_into_a_ruled_state_needs_its_assignee() {
    let workflow = ruled(
        REVIEW,
        vec![rule(AssigneeField::Reviewer, &["reviewer", "architect"])],
    );
    let refused = |reviewer| {
        check(
            &workflow,
            &issue(IN_PROGRESS, reviewer),
            &developer(),
            &to(REVIEW),
        )
    };
    assert_eq!(
        refused(None).unwrap_err(),
        "State review needs reviewer: not set"
    );
    assert_eq!(
        refused(Some("mono-ghost-1")).unwrap_err(),
        "State review needs reviewer: mono-ghost-1 is not a live session"
    );
    assert_eq!(
        refused(Some("mono-qa-1")).unwrap_err(),
        "State review needs reviewer: mono-qa-1 holds role qa, needs one of reviewer, architect"
    );
    assert_eq!(
        refused(Some("mono-plain-1")).unwrap_err(),
        "State review needs reviewer: mono-plain-1 holds no role, needs one of reviewer, architect"
    );
    assert_eq!(refused(Some("mono-reviewer-1")), Ok(()));

    // The issue does not change with a refusal.
    let before = issue(IN_PROGRESS, None);
    let roster = roster();
    let context = MoveContext { roster: &roster };
    assert!(apply_move_in(&workflow, &before, &developer(), to(REVIEW), 2, &context).is_err());
    assert_eq!(before, issue(IN_PROGRESS, None));
    let moved = apply_move_in(
        &workflow,
        &issue(IN_PROGRESS, Some("mono-reviewer-1")),
        &developer(),
        to(REVIEW),
        2,
        &context,
    )
    .unwrap();
    assert_eq!(moved.state, st(REVIEW));
}

/* REQ-048: AC-17 (A-1, D-10): a rule listing root is met only by the
session that holds root; one named for root without holding it, and the
root holder against a rule that does not list root, are refused. */
#[test]
fn root_meets_only_a_rule_that_lists_root() {
    let rooted = ruled(REVIEW, vec![rule(AssigneeField::Reviewer, &["root"])]);
    let move_with = |workflow: &Workflow, reviewer| {
        check(
            workflow,
            &issue(IN_PROGRESS, Some(reviewer)),
            &developer(),
            &to(REVIEW),
        )
    };
    assert_eq!(move_with(&rooted, "mono-root-1"), Ok(()));
    assert_eq!(
        move_with(&rooted, "mono-root-2").unwrap_err(),
        "State review needs reviewer: mono-root-2 holds no role, needs one of root"
    );
    let reviewers = ruled(REVIEW, vec![rule(AssigneeField::Reviewer, &["reviewer"])]);
    assert_eq!(
        move_with(&reviewers, "mono-root-1").unwrap_err(),
        "State review needs reviewer: mono-root-1 holds role root, needs one of reviewer"
    );
}

/* REQ-048: AC-18 (A-1, D-11): the rules apply on `any open` transitions and
to the user's moves; a rule with no roles is met by any live session. */
#[test]
fn rules_bind_every_way_in_and_every_mover() {
    let closing = ruled(CLOSED, vec![rule(AssigneeField::Reviewer, &[])]);
    let close = Move {
        note: "dropped".into(),
        ..to(CLOSED)
    };
    // review -> closed is the `*open` transition.
    assert_eq!(
        check(&closing, &issue(REVIEW, None), &developer(), &close).unwrap_err(),
        "State closed needs reviewer: not set"
    );
    assert_eq!(
        check(
            &closing,
            &issue(REVIEW, Some("mono-plain-1")),
            &developer(),
            &close
        ),
        Ok(())
    );
    assert_eq!(
        check(
            &closing,
            &issue(REVIEW, Some("mono-ghost-1")),
            &developer(),
            &close
        )
        .unwrap_err(),
        "State closed needs reviewer: mono-ghost-1 is not a live session"
    );
    let reviewing = ruled(REVIEW, vec![rule(AssigneeField::Reviewer, &["reviewer"])]);
    assert_eq!(
        check(
            &reviewing,
            &issue(IN_PROGRESS, None),
            &Mover::User,
            &to(REVIEW)
        )
        .unwrap_err(),
        "State review needs reviewer: not set"
    );
}

/* REQ-048: AC-19 (A-1, D-12): in a state with a rule, clearing the field or
setting it to a session that does not meet the rule is refused; other
edits succeed, and the field is not checked in a state without rules. */
#[test]
fn edits_keep_a_ruled_field_meeting_its_rule() {
    let workflow = ruled(REVIEW, vec![rule(AssigneeField::Reviewer, &["reviewer"])]);
    let roster = roster();
    let context = Context {
        exists: &|_| false,
        live: &|n| roster.is_live(n),
    };
    let edit = |issue: &Issue, change: Edit| {
        fields::edit_in(issue, change, Who::User, 2, &context, &workflow, &roster)
            .map(|next| next.reviewer)
            .map_err(|e| e.to_string())
    };
    let reviewed = issue(REVIEW, Some("mono-reviewer-1"));
    let reviewer = |value: Option<&str>| Edit {
        reviewer: Some(value.map(str::to_owned)),
        note: "reassign".into(),
        ..Edit::default()
    };
    assert_eq!(
        edit(&reviewed, reviewer(None)).unwrap_err(),
        "State review needs reviewer: not set"
    );
    assert_eq!(
        edit(&reviewed, reviewer(Some("mono-qa-1"))).unwrap_err(),
        "State review needs reviewer: mono-qa-1 holds role qa, needs one of reviewer"
    );
    let other = Edit {
        next_step: Some("write the docs".into()),
        owner: Some(Some("mono-plain-1".into())),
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
        vec![rule(AssigneeField::Owner, &["developer"])],
    );
    let at = workflow
        .states
        .iter()
        .position(|s| s.id.as_str() == REVIEW)
        .unwrap();
    workflow.states[at].rules = vec![rule(AssigneeField::Owner, &["qa"])];
    workflow
}
fn owner(name: Option<&str>) -> fields::Assignees {
    fields::Assignees {
        owner: Some(name.map(str::to_owned)),
        ..fields::Assignees::default()
    }
}

/* REQ-048: AC-18, D-11 (A-1): the user's page move sets assignees with the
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
        (moved.state.clone(), moved.owner.as_deref()),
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
        owner: Some(Some("mono-qa-1".into())),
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
        "State in-progress needs owner: mono-qa-1 holds role qa, needs one of developer"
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
        "State review needs owner: mono-plain-1 holds no role, needs one of qa"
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

/* REQ-048: AC-18, D-11 (A-1): assignees arrive as a name (set), null
(clear) or absent (unchanged). */
#[test]
fn page_move_assignees_tell_null_from_absent() {
    let read: fields::Assignees =
        serde_json::from_str(r#"{"owner": "mono-qa-1", "reviewer": null}"#).unwrap();
    assert_eq!(read.owner, Some(Some("mono-qa-1".into())));
    assert_eq!(read.reviewer, Some(None));
    assert_eq!(read.qa_owner, None);
    assert!(
        serde_json::from_str::<fields::Assignees>("{}")
            .unwrap()
            .is_empty()
    );
    assert!(serde_json::from_str::<fields::Assignees>(r#"{"tester": "x"}"#).is_err());
}
