use super::*;
use crate::issues::fields::{self, Context};
use crate::workflow::{AssignRule, default_workflow, states::*};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
/// Issue `number` in `state` with `priority` and its three assignees.
fn issue(
    number: u32,
    state: &str,
    priority: i64,
    owner: Option<&str>,
    reviewer: Option<&str>,
    qa_owner: Option<&str>,
) -> Issue {
    let context = Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let new = fields::NewIssue {
        title: format!("Issue {number}"),
        criteria: vec!["works".into()],
        owner: owner.map(str::to_owned),
        reviewer: reviewer.map(str::to_owned),
        qa_owner: qa_owner.map(str::to_owned),
        priority: Some(priority),
        ..fields::NewIssue::default()
    };
    let mut issue = fields::create(number, new, &st(DEFINED), Who::User, 1, &context).unwrap();
    issue.state = st(state);
    issue
}
const DEV: &str = "p-developer-1";
const REV: &str = "p-reviewer-1";
const QA_: &str = "p-qa-1";

fn roster() -> Roster {
    Roster::new([
        (DEV.into(), Some("developer".into())),
        (REV.into(), Some("reviewer".into())),
        (QA_.into(), Some("qa".into())),
        ("p-root-1".into(), Some("root".into())),
        ("p-pm-1".into(), Some("project-manager".into())),
    ])
}

/* REQ-043: AC-42 the responsible field of each default state follows
the workflow's structure (W-2, D-B2): reviewer where a move needs a mover
other than the owner, QA owner where a move leads into the release state,
owner elsewhere; a state's assignment rules come first. */
#[test]
fn derives_the_responsible_field_from_the_workflow() {
    let workflow = default_workflow();
    let field = |s: &str| responsible(&workflow, &st(s));
    assert_eq!(field(DEFINED), AssigneeField::Owner);
    assert_eq!(field(IN_PROGRESS), AssigneeField::Owner);
    assert_eq!(field(FIX), AssigneeField::Owner);
    assert_eq!(field(REVIEW), AssigneeField::Reviewer);
    assert_eq!(field(QA), AssigneeField::QaOwner);

    let mut ruled = default_workflow();
    let at = ruled
        .states
        .iter()
        .position(|s| s.id.as_str() == IN_PROGRESS)
        .unwrap();
    ruled.states[at].rules = vec![AssignRule {
        field: AssigneeField::QaOwner,
        roles: vec![],
    }];
    assert_eq!(
        responsible(&ruled, &st(IN_PROGRESS)),
        AssigneeField::QaOwner
    );
}

/* REQ-043: AC-42 a session gets first an issue where it is the
state's responsible field (reviewer of an issue in review) before one where
it is not (owner of an issue in review), whatever the board order; between
issues it is responsible for (owner in in-progress, reviewer in review),
board order (priority, then number) decides; released and closed issues
never count; the others are counted. */
#[test]
fn picks_the_responsible_issue_first_then_board_order() {
    let workflow = default_workflow();
    let issues = vec![
        issue(1, REVIEW, 1, Some(REV), None, None),
        issue(2, REVIEW, 5, Some(DEV), Some(REV), None),
        issue(3, RELEASED, 0, Some(REV), None, None),
        issue(4, CLOSED, 0, None, Some(REV), None),
        issue(5, DEFINED, 9, Some(REV), None, None),
    ];
    let on = working_on(&workflow, &issues, REV, None).unwrap();
    assert_eq!((on.number, on.field), (2, AssigneeField::Reviewer));
    assert_eq!(on.state, st(REVIEW));
    assert_eq!(on.title, "Issue 2");
    assert_eq!(on.others, 2, "#1 and #5; released and closed never count");
    assert_eq!(on.wip, 1, "only the review it is reviewer of");

    // The developer owns #2 in review (not its responsible field) and
    // nothing else: #2, as owner.
    let on = working_on(&workflow, &issues, DEV, None).unwrap();
    assert_eq!(
        (on.number, on.field, on.others, on.wip),
        (2, AssigneeField::Owner, 0, 0)
    );

    // Owner in in-progress and reviewer in review are both responsible:
    // board order, so the earlier in-progress issue, holding two (W-9).
    let both = vec![
        issue(6, IN_PROGRESS, 2, Some(REV), None, None),
        issue(7, REVIEW, 3, Some(DEV), Some(REV), None),
    ];
    let on = working_on(&workflow, &both, REV, None).unwrap();
    assert_eq!(
        (on.number, on.field, on.others, on.wip),
        (6, AssigneeField::Owner, 1, 2)
    );

    // Ties: priority, then number.
    let tied = vec![
        issue(7, DEFINED, 2, Some(DEV), None, None),
        issue(6, DEFINED, 2, Some(DEV), None, None),
        issue(8, DEFINED, 1, Some(DEV), None, None),
    ];
    let on = working_on(&workflow, &tied, DEV, None).unwrap();
    assert_eq!((on.number, on.others), (8, 2));
    let tied = &tied[..2];
    assert_eq!(working_on(&workflow, tied, DEV, None).unwrap().number, 6);

    // Holding nothing open: none.
    assert_eq!(working_on(&workflow, &issues[2..4], REV, None), None);
    assert_eq!(working_on(&workflow, &issues, "p-plain-1", None), None);
}

/* REQ-043: W-10 (A-2) the current issue carries the project goal as given. */
#[test]
fn carries_the_project_goal() {
    let workflow = default_workflow();
    let issues = vec![issue(1, IN_PROGRESS, 1, Some(DEV), None, None)];
    let on = working_on(&workflow, &issues, DEV, Some("Ship 0.7.0")).unwrap();
    assert_eq!(on.project_goal.as_deref(), Some("Ship 0.7.0"));
    assert_eq!(on.release_goal, None, "no release cards on this base");
}

/* REQ-043: AC-46 the active set: the owner in in-progress and fix,
the reviewer in review and the QA owner in qa are active; the start state,
final and not-open states are not; nor is a state marked wip: false; nor is
an assignee that is not the state's responsible field. */
#[test]
fn finds_the_active_issues() {
    let workflow = default_workflow();
    let holder = |i: &Issue| active_holder(&workflow, i).map(str::to_owned);
    let all = Some(DEV);
    let full = |s: &str| issue(1, s, 1, all, Some(REV), Some(QA_));
    assert_eq!(holder(&full(IN_PROGRESS)).as_deref(), Some(DEV));
    assert_eq!(holder(&full(FIX)).as_deref(), Some(DEV));
    assert_eq!(holder(&full(REVIEW)).as_deref(), Some(REV));
    assert_eq!(holder(&full(QA)).as_deref(), Some(QA_));
    assert_eq!(holder(&full(DEFINED)), None, "the start state is a queue");
    assert_eq!(holder(&full(RELEASED)), None);
    assert_eq!(holder(&full(CLOSED)), None);
    assert_eq!(
        holder(&issue(1, REVIEW, 1, Some(DEV), None, None)),
        None,
        "review with no reviewer waits on nobody"
    );

    let mut parked = default_workflow();
    let at = parked
        .states
        .iter()
        .position(|s| s.id.as_str() == FIX)
        .unwrap();
    parked.states[at].wip = false;
    assert_eq!(active_holder(&parked, &full(FIX)), None, "wip: false");
    assert_eq!(active_holder(&parked, &full(IN_PROGRESS)), Some(DEV));
}

fn with_state(i: &Issue, state: &str) -> Issue {
    Issue {
        state: st(state),
        ..i.clone()
    }
}
fn with_reviewer(i: &Issue, reviewer: &str) -> Issue {
    Issue {
        reviewer: Some(reviewer.into()),
        ..i.clone()
    }
}

/* REQ-043: AC-47 assigning a session as reviewer of a second issue in
review is refused naming the issue it reviews; moving its queued issue into
in-progress while it owns one in fix is refused the same way; the change
that keeps an existing hold, and one into a state it is not responsible
for, pass. */
#[test]
fn refuses_a_second_active_issue() {
    let workflow = default_workflow();
    let issues = vec![
        issue(1, REVIEW, 1, Some("p-developer-2"), Some(REV), None),
        issue(2, REVIEW, 2, Some("p-developer-2"), None, None),
        issue(3, FIX, 3, Some(DEV), None, None),
        issue(4, DEFINED, 4, Some(DEV), Some(REV), None),
    ];
    let check = |before: &Issue, next: &Issue| {
        check_wip(&workflow, &issues, before, next, &roster()).map_err(|e| e.to_string())
    };
    let refused = check(&issues[1], &with_reviewer(&issues[1], REV)).unwrap_err();
    assert_eq!(
        refused,
        "WIP 1: p-reviewer-1 already works on #1 Issue 1; unassign it there or move #1 back to a queue state first"
    );
    let refused = check(&issues[3], &with_state(&issues[3], IN_PROGRESS)).unwrap_err();
    assert!(
        refused.contains("p-developer-1 already works on #3"),
        "{refused}"
    );

    // Keeping the hold: #3 stays the developer's in fix with a new reviewer.
    assert_eq!(check(&issues[2], &with_reviewer(&issues[2], REV)), Ok(()));
    // Moving #1 from review to fix hands it to its owner, who holds nothing.
    assert_eq!(check(&issues[0], &with_state(&issues[0], FIX)), Ok(()));
    // A change in the queue state never counts.
    assert_eq!(check(&issues[3], &with_reviewer(&issues[3], QA_)), Ok(()));
}

/* REQ-043: AC-47 the root holder and a project-manager session are not
limited. */
#[test]
fn does_not_limit_root_or_the_project_manager() {
    let workflow = default_workflow();
    for coordinator in ["p-root-1", "p-pm-1"] {
        let issues = vec![
            issue(1, IN_PROGRESS, 1, Some(coordinator), None, None),
            issue(2, DEFINED, 2, Some(coordinator), None, None),
        ];
        let next = with_state(&issues[1], IN_PROGRESS);
        assert_eq!(
            check_wip(&workflow, &issues, &issues[1], &next, &roster()),
            Ok(()),
            "{coordinator}"
        );
    }
    assert!(is_exempt(Some("root")) && is_exempt(Some("project-manager")));
    assert!(!is_exempt(Some("requirements")) && !is_exempt(None));
}

/* REQ-043: AC-49 a session that holds two active issues from before
the limit shows WIP 2 and cannot gain a third; its existing holds may still
change. */
#[test]
fn keeps_an_existing_excess_from_growing() {
    let workflow = default_workflow();
    let issues = vec![
        issue(1, IN_PROGRESS, 1, Some(DEV), None, None),
        issue(2, FIX, 2, Some(DEV), None, None),
        issue(3, DEFINED, 3, Some(DEV), None, None),
    ];
    assert_eq!(working_on(&workflow, &issues, DEV, None).unwrap().wip, 2);
    let third = with_state(&issues[2], IN_PROGRESS);
    assert!(check_wip(&workflow, &issues, &issues[2], &third, &roster()).is_err());
    let kept = with_reviewer(&issues[1], REV);
    assert_eq!(
        check_wip(&workflow, &issues, &issues[1], &kept, &roster()),
        Ok(())
    );
}

/// `i` after a move into `state` with `result`, as the history records it.
fn moved(i: &Issue, state: &str, result: Option<Verdict>) -> Issue {
    let mut next = with_state(i, state);
    next.history.push(crate::issues::Change {
        at: 2,
        who: Who::Session(REV.into()),
        kind: ChangeKind::Move,
        from: Some(i.state.clone()),
        to: Some(st(state)),
        result,
        note: "verdict".into(),
        evidence: String::new(),
        commit: String::new(),
    });
    next
}

/* REQ-043: AC-42 (D-B11) an issue a session holds actively ranks above a
queued one of higher priority; a release card naming it never counts. */
#[test]
fn ranks_active_holds_above_queued_ones() {
    let workflow = default_workflow();
    let mut card = issue(1, IN_PROGRESS, 0, Some(DEV), None, None);
    card.kind = Kind::Release;
    let issues = vec![
        card,
        issue(5, DEFINED, 1, Some(DEV), None, None),
        issue(9, IN_PROGRESS, 9, Some(DEV), None, None),
    ];
    let on = working_on(&workflow, &issues, DEV, None).unwrap();
    assert_eq!((on.number, on.others, on.wip), (9, 1, 1));
    assert!(!is_work(&issues[0]) && is_work(&issues[1]));
}

/* REQ-043: AC-49 (D-B12) a NOT PASS verdict that returns an issue to its
owner while the owner works on another is not refused: the owner holds two
(WIP 2), the returned fix is its current issue whatever the board order,
and the next change that would add a third is refused; a verdict that also
hands the issue to someone else is checked as an assignment. */
#[test]
fn lets_a_returned_fix_exceed_the_limit_visibly() {
    let workflow = default_workflow();
    let working = issue(1, IN_PROGRESS, 1, Some(DEV), None, None);
    let reviewed = issue(2, REVIEW, 9, Some(DEV), Some(REV), None);
    let queued = issue(3, DEFINED, 2, Some(DEV), None, None);
    let returned = moved(&reviewed, FIX, Some(Verdict::NotPass));
    let before = vec![working.clone(), reviewed.clone(), queued.clone()];
    assert_eq!(
        check_wip(&workflow, &before, &reviewed, &returned, &roster()),
        Ok(())
    );
    assert!(is_returned(&returned) && !is_returned(&working));

    let after = vec![working.clone(), returned.clone(), queued.clone()];
    let on = working_on(&workflow, &after, DEV, None).unwrap();
    assert_eq!((on.number, on.field, on.wip), (2, AssigneeField::Owner, 2));
    let third = moved(&queued, IN_PROGRESS, None);
    let refused = check_wip(&workflow, &after, &queued, &third, &roster()).unwrap_err();
    assert!(
        refused.to_string().contains("already works on #1"),
        "{refused}"
    );

    // The same verdict giving the fix to another session that works on
    // something is an assignment, and refused.
    let busy = issue(4, IN_PROGRESS, 4, Some("p-developer-2"), None, None);
    let handed = Issue {
        owner: Some("p-developer-2".into()),
        ..returned.clone()
    };
    let with_busy = vec![working, reviewed.clone(), queued, busy];
    assert!(check_wip(&workflow, &with_busy, &reviewed, &handed, &roster()).is_err());
    // A PASS or plain move is no verdict return.
    let plain = moved(&reviewed, FIX, None);
    assert!(check_wip(&workflow, &before, &reviewed, &plain, &roster()).is_err());
}
