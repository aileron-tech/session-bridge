use super::*;
use crate::issues::fields::{self, Context};
use crate::issues::release::{ReleaseState, Version};
use crate::workflow::{AssignRule, default_workflow, states::*};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn version(text: &str) -> Version {
    Version::parse(text).unwrap()
}
fn issue(number: u32, state: &str, priority: i64, assigned: Option<&str>) -> Issue {
    let context = Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let new = fields::NewIssue {
        title: format!("Issue {number}"),
        criteria: vec!["works".into()],
        assigned: assigned.map(str::to_owned),
        priority: Some(priority),
        release: Some(version("0.8.0")),
        ..fields::NewIssue::default()
    };
    let mut issue = fields::create(number, new, &st(DEFINED), Who::User, 1, &context).unwrap();
    issue.state = st(state);
    issue
}
fn release(number: u32, name: &str, state: ReleaseState, priority: i64) -> Issue {
    let mut card = issue(number, state.as_str(), priority, None);
    card.kind = Kind::Release;
    card.version = Some(version(name));
    card.release = None;
    card
}
fn project(mut issues: Vec<Issue>) -> Vec<Issue> {
    issues.push(release(120, "0.8.0", ReleaseState::Frozen, 1));
    issues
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
fn with_state(i: &Issue, state: &str) -> Issue {
    Issue {
        state: st(state),
        ..i.clone()
    }
}
fn with_assigned(i: &Issue, assigned: &str) -> Issue {
    Issue {
        assigned: Some(assigned.into()),
        ..i.clone()
    }
}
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

/* REQ-060: current responsibility is assigned; old phase slots never become an implicit fallback. */
#[test]
fn responsible_field_is_always_assigned() {
    let mut workflow = default_workflow();
    for state in [DEFINED, IN_PROGRESS, FIX, REVIEW, QA] {
        assert_eq!(responsible(&workflow, &st(state)), AssigneeField::Assigned);
    }
    workflow.states[1].rules = vec![AssignRule {
        field: AssigneeField::QaOwner,
        roles: vec![],
    }];
    assert_eq!(
        responsible(&workflow, &st(IN_PROGRESS)),
        AssigneeField::Assigned
    );
}

/* REQ-060: active current assignments rank above queues; legacy provenance never counts as assignment. */
#[test]
fn picks_active_assignment_then_board_order() {
    let workflow = queued_workflow();
    let mut historical = issue(1, REVIEW, 1, None);
    historical.owner = Some(REV.into());
    let issues = project(vec![
        historical,
        issue(2, REVIEW, 5, Some(REV)),
        issue(3, RELEASED, 0, Some(REV)),
        issue(4, CLOSED, 0, Some(REV)),
        issue(5, DEFINED, 9, Some(REV)),
    ]);
    let on = working_on(&workflow, &issues, REV, None).unwrap();
    assert_eq!((on.number, on.field), (2, AssigneeField::Assigned));
    assert_eq!(on.state, st(REVIEW));
    assert_eq!(on.title, "Issue 2");
    assert_eq!((on.others, on.wip), (1, 1));
    assert_eq!(working_on(&workflow, &issues, DEV, None), None);
    let both = project(vec![
        issue(6, IN_PROGRESS, 2, Some(REV)),
        issue(7, REVIEW, 3, Some(REV)),
    ]);
    let on = working_on(&workflow, &both, REV, None).unwrap();
    assert_eq!(
        (on.number, on.field, on.others, on.wip),
        (6, AssigneeField::Assigned, 1, 2)
    );
    let tied = project(vec![
        issue(7, DEFINED, 2, Some(DEV)),
        issue(6, DEFINED, 2, Some(DEV)),
        issue(8, DEFINED, 1, Some(DEV)),
    ]);
    assert_eq!(working_on(&workflow, &tied, DEV, None).unwrap().number, 8);
    assert_eq!(
        working_on(&workflow, &tied[..2], DEV, None).unwrap().number,
        6
    );
    assert_eq!(working_on(&workflow, &issues[2..4], REV, None), None);
    assert_eq!(working_on(&workflow, &issues, "p-plain-1", None), None);
}

/* REQ-060: current work retains the existing project goal projection. */
#[test]
fn carries_the_project_goal() {
    let issues = project(vec![issue(1, IN_PROGRESS, 1, Some(DEV))]);
    let on = working_on(&default_workflow(), &issues, DEV, Some("Ship 0.8.0")).unwrap();
    assert_eq!(on.project_goal.as_deref(), Some("Ship 0.8.0"));
    assert_eq!(on.release_goal, None, "release goals are not implemented");
}

/* REQ-060: stage activity remains open/nonfinal/wip and uses only assigned. */
#[test]
fn finds_the_active_issues() {
    let workflow = default_workflow();
    for state in [DEFINED, IN_PROGRESS, FIX, REVIEW, QA] {
        assert_eq!(
            active_holder(&workflow, &issue(1, state, 1, Some(DEV))),
            Some(DEV)
        );
    }
    for state in [RELEASED, CLOSED] {
        assert_eq!(
            active_holder(&workflow, &issue(1, state, 1, Some(DEV))),
            None
        );
    }
    assert_eq!(active_holder(&workflow, &issue(1, REVIEW, 1, None)), None);
    let mut parked = workflow;
    parked
        .states
        .iter_mut()
        .find(|s| s.id.as_str() == FIX)
        .unwrap()
        .wip = false;
    assert_eq!(active_holder(&parked, &issue(1, FIX, 1, Some(DEV))), None);
    assert_eq!(
        active_holder(&parked, &issue(1, IN_PROGRESS, 1, Some(DEV))),
        Some(DEV)
    );
}

/* REQ-060: assigning or starting a second active-release issue is refused; existing holds/queues remain editable. */
#[test]
fn refuses_a_second_active_issue() {
    let workflow = queued_workflow();
    let issues = project(vec![
        issue(1, REVIEW, 1, Some(REV)),
        issue(2, REVIEW, 2, None),
        issue(3, FIX, 3, Some(DEV)),
        issue(4, DEFINED, 4, Some(DEV)),
    ]);
    let check = |before: &Issue, next: &Issue| {
        check_wip(&workflow, &issues, before, next, &roster()).map_err(|e| e.to_string())
    };
    assert_eq!(
        check(&issues[1], &with_assigned(&issues[1], REV)).unwrap_err(),
        "WIP 1: p-reviewer-1 already works on #1 Issue 1; unassign it there or move #1 back to a queue state first"
    );
    assert!(
        check(&issues[3], &with_state(&issues[3], IN_PROGRESS))
            .unwrap_err()
            .contains("p-developer-1 already works on #3")
    );
    assert_eq!(check(&issues[2], &issues[2]), Ok(()));
    assert_eq!(
        check(
            &issues[0],
            &with_assigned(&with_state(&issues[0], FIX), "p-developer-2")
        ),
        Ok(())
    );
    assert_eq!(check(&issues[3], &with_assigned(&issues[3], QA_)), Ok(()));
}

/* REQ-060: coordinator WIP exemptions remain, within the selected release. */
#[test]
fn does_not_limit_root_or_the_project_manager() {
    let workflow = default_workflow();
    for coordinator in ["p-root-1", "p-pm-1"] {
        let issues = project(vec![
            issue(1, IN_PROGRESS, 1, Some(coordinator)),
            issue(2, DEFINED, 2, Some(coordinator)),
        ]);
        assert_eq!(
            check_wip(
                &workflow,
                &issues,
                &issues[1],
                &with_state(&issues[1], IN_PROGRESS),
                &roster()
            ),
            Ok(())
        );
    }
    assert!(is_exempt(Some("root")) && is_exempt(Some("project-manager")));
    assert!(!is_exempt(Some("requirements")) && !is_exempt(None));
}

/* REQ-060: existing excess remains visible, cannot grow, and does not prevent unrelated field edits. */
#[test]
fn keeps_an_existing_excess_from_growing() {
    let workflow = queued_workflow();
    let issues = project(vec![
        issue(1, IN_PROGRESS, 1, Some(DEV)),
        issue(2, FIX, 2, Some(DEV)),
        issue(3, DEFINED, 3, Some(DEV)),
    ]);
    assert_eq!(working_on(&workflow, &issues, DEV, None).unwrap().wip, 2);
    assert!(
        check_wip(
            &workflow,
            &issues,
            &issues[2],
            &with_state(&issues[2], IN_PROGRESS),
            &roster()
        )
        .is_err()
    );
    let mut kept = issues[1].clone();
    kept.title = "Edited title".into();
    assert_eq!(
        check_wip(&workflow, &issues, &issues[1], &kept, &roster()),
        Ok(())
    );
}

/* REQ-060: active work ranks above queues, while a release card naming the agent is never work. */
#[test]
fn ranks_active_holds_above_queued_ones() {
    let mut card = release(120, "0.8.0", ReleaseState::Frozen, 0);
    card.assigned = Some(DEV.into());
    let issues = vec![
        card,
        issue(5, DEFINED, 1, Some(DEV)),
        issue(9, IN_PROGRESS, 9, Some(DEV)),
    ];
    let on = working_on(&queued_workflow(), &issues, DEV, None).unwrap();
    assert_eq!((on.number, on.others, on.wip), (9, 1, 1));
    assert!(!is_work(&issues[0]) && is_work(&issues[1]));
}

/* REQ-060: a verdict may return to its historical developer with visible excess, but cannot assign a fresh busy agent. */
#[test]
fn lets_a_returned_fix_exceed_the_limit_visibly() {
    let workflow = queued_workflow();
    let working = issue(1, IN_PROGRESS, 1, Some(DEV));
    let mut reviewed = issue(2, REVIEW, 9, Some(REV));
    reviewed
        .assignment_history
        .push(crate::issues::StageAssignment {
            state: st(IN_PROGRESS),
            session: DEV.into(),
            role: Some("developer".into()),
            who: Who::User,
            at: 1,
        });
    let queued = issue(3, DEFINED, 2, Some(DEV));
    let returned = with_assigned(&moved(&reviewed, FIX, Some(Verdict::NotPass)), DEV);
    let before = project(vec![working.clone(), reviewed.clone(), queued.clone()]);
    assert_eq!(
        check_wip(&workflow, &before, &reviewed, &returned, &roster()),
        Ok(())
    );
    assert!(is_returned(&returned) && !is_returned(&working));
    let after = project(vec![working.clone(), returned.clone(), queued.clone()]);
    let on = working_on(&workflow, &after, DEV, None).unwrap();
    assert_eq!(
        (on.number, on.field, on.wip),
        (2, AssigneeField::Assigned, 2)
    );
    assert!(
        check_wip(
            &workflow,
            &after,
            &queued,
            &moved(&queued, IN_PROGRESS, None),
            &roster()
        )
        .unwrap_err()
        .to_string()
        .contains("already works on #1")
    );
    let busy = issue(4, IN_PROGRESS, 4, Some("p-developer-2"));
    let handed = with_assigned(&returned, "p-developer-2");
    let with_busy = project(vec![working, reviewed.clone(), queued, busy]);
    assert!(check_wip(&workflow, &with_busy, &reviewed, &handed, &roster()).is_err());
    let plain = with_assigned(&moved(&reviewed, FIX, None), DEV);
    assert!(check_wip(&workflow, &before, &reviewed, &plain, &roster()).is_err());
}

/* REQ-043: only an independent session or the user may return a busy developer's historical work. */
#[test]
fn rejects_a_self_verdict_but_allows_independent_returns() {
    let mut workflow = queued_workflow();
    workflow
        .states
        .iter_mut()
        .find(|s| s.id.as_str() == REVIEW)
        .unwrap()
        .wip = false;
    let held = issue(1, IN_PROGRESS, 1, Some(DEV));
    let mut reviewed = issue(2, REVIEW, 2, Some(DEV));
    reviewed
        .assignment_history
        .push(crate::issues::StageAssignment {
            state: st(IN_PROGRESS),
            session: DEV.into(),
            role: Some("developer".into()),
            who: Who::User,
            at: 1,
        });
    let issues = project(vec![held, reviewed.clone()]);
    let mut returned = moved(&reviewed, FIX, Some(Verdict::NotPass));
    for who in [Who::Session(REV.into()), Who::User] {
        returned.history.last_mut().unwrap().who = who;
        assert_eq!(
            check_wip(&workflow, &issues, &reviewed, &returned, &roster()),
            Ok(())
        );
    }
    returned.history.last_mut().unwrap().who = Who::Session(DEV.into());
    assert!(matches!(
        check_wip(&workflow, &issues, &reviewed, &returned, &roster()),
        Err(IssueError::Wip { .. })
    ));
}

/* REQ-060: future #27/#121 remains assigned without blocking #124/#120 or consuming current WIP. */
#[test]
fn future_release_assignment_does_not_block_current_review() {
    let workflow = default_workflow();
    let mut future = issue(27, REVIEW, 0, Some(REV));
    future.release = Some(version("0.9.0"));
    let current = issue(124, REVIEW, 10, None);
    let issues = project(vec![
        future.clone(),
        current.clone(),
        release(121, "0.9.0", ReleaseState::Planning, 2),
    ]);
    let assigned = with_assigned(&current, REV);
    assert_eq!(
        check_wip(&workflow, &issues, &current, &assigned, &roster()),
        Ok(())
    );
    assert_eq!(future.assigned.as_deref(), Some(REV));
    let queued = working_on(&workflow, &issues, REV, None).unwrap();
    assert_eq!((queued.number, queued.wip), (27, 0));
    let mut after = issues;
    after[1] = assigned;
    let on = working_on(&workflow, &after, REV, None).unwrap();
    assert_eq!((on.number, on.others, on.wip), (124, 1, 1));
    assert_eq!(
        active(&workflow, &after, REV)
            .iter()
            .map(|i| i.number)
            .collect::<Vec<_>>(),
        vec![124]
    );
}

/* REQ-060: ambiguous or missing active release refuses a work start and yields no active projection. */
#[test]
fn missing_or_tied_release_refuses_start() {
    let workflow = default_workflow();
    let queued = issue(1, DEFINED, 1, Some(DEV));
    let next = with_state(&queued, IN_PROGRESS);
    let mut issues = vec![queued.clone()];
    assert!(matches!(
        check_wip(&workflow, &issues, &queued, &next, &roster()),
        Err(IssueError::Release(_))
    ));
    issues.extend([
        release(120, "0.8.0", ReleaseState::Planning, 1),
        release(121, "0.9.0", ReleaseState::Planning, 1),
    ]);
    assert!(matches!(
        check_wip(&workflow, &issues, &queued, &next, &roster()),
        Err(IssueError::Release(_))
    ));
    issues[0] = next;
    assert_eq!(working_on(&workflow, &issues, DEV, None).unwrap().wip, 0);
    assert!(active(&workflow, &issues, DEV).is_empty());
}

/* REQ-060: changing release priority reselects occupancy without clearing assignments or evidence. */
#[test]
fn release_switch_changes_occupancy_without_erasing_assignments() {
    let workflow = default_workflow();
    let current = issue(124, REVIEW, 2, Some(REV));
    let mut future = issue(27, REVIEW, 1, Some(REV));
    future.release = Some(version("0.9.0"));
    let mut issues = vec![
        current,
        future,
        release(120, "0.8.0", ReleaseState::Planning, 1),
        release(121, "0.9.0", ReleaseState::Planning, 2),
    ];
    assert_eq!(
        working_on(&workflow, &issues, REV, None).unwrap().number,
        124
    );
    let history = issues[0].history.clone();
    issues[3].priority = 0;
    let on = working_on(&workflow, &issues, REV, None).unwrap();
    assert_eq!((on.number, on.wip), (27, 1));
    assert_eq!(issues[0].assigned.as_deref(), Some(REV));
    assert_eq!(issues[0].history, history);
}

/* REQ-060: missing selection blocks new execution, not unrelated edits to preserved in-flight records. */
#[test]
fn missing_selection_does_not_block_unrelated_existing_work_edits() {
    let before = issue(1, IN_PROGRESS, 1, Some(DEV));
    let mut next = before.clone();
    next.title = "Preserve running evidence while release order is resolved".into();
    assert_eq!(
        check_wip(
            &default_workflow(),
            std::slice::from_ref(&before),
            &before,
            &next,
            &roster()
        ),
        Ok(())
    );
    let reassigned = with_assigned(&before, REV);
    assert!(matches!(
        check_wip(
            &default_workflow(),
            std::slice::from_ref(&before),
            &before,
            &reassigned,
            &roster()
        ),
        Err(IssueError::Release(_))
    ));
}

/* REQ-060: priority and freeze switches cannot activate two queued holds for one nonexempt agent. */
#[test]
fn release_selection_refuses_new_active_duplicates() {
    let workflow = default_workflow();
    let mut one = issue(27, REVIEW, 1, Some(REV));
    one.release = Some(version("0.9.0"));
    let mut two = issue(28, REVIEW, 2, Some(REV));
    two.release = one.release.clone();
    let before = vec![
        one,
        two,
        release(120, "0.8.0", ReleaseState::Planning, 1),
        release(121, "0.9.0", ReleaseState::Planning, 2),
    ];
    for freeze in [false, true] {
        let mut after = before.clone();
        if freeze {
            after[3].state = ReleaseState::Frozen.id();
        } else {
            after[3].priority = 0;
        }
        let error =
            check_release_selection(&before, &after, &roster(), &|_| &workflow).unwrap_err();
        assert!(
            matches!(error, IssueError::Wip { number: 27, .. }),
            "{error}"
        );
    }
    assert_eq!(before[0].assigned.as_deref(), Some(REV));
    assert_eq!(before[1].assigned.as_deref(), Some(REV));
}

/* REQ-060: unchanged selection preserves intentional active excess and future queued assignments. */
#[test]
fn unchanged_selection_does_not_reject_existing_excess() {
    let workflow = default_workflow();
    let before = project(vec![
        issue(1, IN_PROGRESS, 1, Some(DEV)),
        issue(2, FIX, 2, Some(DEV)),
        release(121, "0.9.0", ReleaseState::Planning, 2),
    ]);
    let mut after = before.clone();
    let mut queued = issue(27, REVIEW, 1, Some(REV));
    queued.release = Some(version("0.9.0"));
    after.push(queued.clone());
    queued.number = 28;
    after.push(queued);
    assert_eq!(
        check_release_selection(&before, &after, &roster(), &|_| &workflow),
        Ok(())
    );
}

/* REQ-060: release-switch occupancy uses each pinned stage, including states absent from the latest workflow. */
#[test]
fn release_selection_uses_each_pinned_workflow() {
    let current = default_workflow();
    let mut old = current.clone();
    old.states
        .iter_mut()
        .find(|s| s.id == st(REVIEW))
        .unwrap()
        .id = st("legacy-review");
    for transition in &mut old.transitions {
        if transition.to == st(REVIEW) {
            transition.to = st("legacy-review");
        }
        if transition.from == crate::workflow::Source::State(st(REVIEW)) {
            transition.from = crate::workflow::Source::State(st("legacy-review"));
        }
    }
    let mut one = issue(27, REVIEW, 1, Some(REV));
    one.release = Some(version("0.9.0"));
    let mut two = issue(28, "legacy-review", 2, Some(REV));
    two.release = one.release.clone();
    let before = vec![
        one,
        two,
        release(120, "0.8.0", ReleaseState::Planning, 1),
        release(121, "0.9.0", ReleaseState::Planning, 2),
    ];
    let mut after = before.clone();
    after[3].priority = 0;
    assert!(matches!(
        check_release_selection(&before, &after, &roster(), &|issue| if issue.number == 28 {
            &old
        } else {
            &current
        }),
        Err(IssueError::Wip { .. })
    ));
    old.states
        .iter_mut()
        .find(|s| s.id == st("legacy-review"))
        .unwrap()
        .wip = false;
    assert_eq!(
        check_release_selection(&before, &after, &roster(), &|issue| if issue.number == 28 {
            &old
        } else {
            &current
        }),
        Ok(())
    );
}

/* REQ-060: coordinator exemptions apply when a release becomes active as well as on individual assignment. */
#[test]
fn release_selection_preserves_coordinator_exemptions() {
    let workflow = default_workflow();
    for coordinator in ["p-root-1", "p-pm-1"] {
        let mut one = issue(27, IN_PROGRESS, 1, Some(coordinator));
        one.release = Some(version("0.9.0"));
        let mut two = issue(28, IN_PROGRESS, 2, Some(coordinator));
        two.release = one.release.clone();
        let before = vec![
            one,
            two,
            release(120, "0.8.0", ReleaseState::Planning, 1),
            release(121, "0.9.0", ReleaseState::Planning, 2),
        ];
        let mut after = before.clone();
        after[3].priority = 0;
        assert_eq!(
            check_release_selection(&before, &after, &roster(), &|_| &workflow),
            Ok(())
        );
    }
}

/* REQ-060: a release tie or no eligible release does not turn a metadata edit into an execution grant. */
#[test]
fn unresolved_selection_stays_metadata_without_occupancy() {
    let workflow = default_workflow();
    let before = vec![
        release(120, "0.8.0", ReleaseState::Planning, 1),
        release(121, "0.9.0", ReleaseState::Planning, 2),
    ];
    let mut tied = before.clone();
    tied[1].priority = 1;
    assert_eq!(
        check_release_selection(&before, &tied, &roster(), &|_| &workflow),
        Ok(())
    );
    assert_eq!(
        check_release_selection(&before, &[], &roster(), &|_| &workflow),
        Ok(())
    );
    let queued = issue(1, DEFINED, 1, Some(DEV));
    assert!(matches!(
        check_wip(
            &workflow,
            &tied,
            &queued,
            &with_state(&queued, IN_PROGRESS),
            &roster()
        ),
        Err(IssueError::Release(_))
    ));
}

/* REQ-060: assigned active-release clarify work counts even in a start state;
only unassigned, future-release and explicitly non-WIP queues are excluded. */
#[test]
fn assigned_default_clarification_counts_toward_wip() {
    let mut workflow = default_workflow();
    let actor = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let roster = Roster::new([(actor.into(), Some("clarify".into()))]);
    let first = issue(1, DEFINED, 1, Some(actor));
    let second = issue(2, DEFINED, 2, None);
    let issues = project(vec![first.clone(), second.clone()]);
    assert_eq!(active_holder(&workflow, &first), Some(actor));
    assert_eq!(active_holder(&workflow, &second), None);
    assert!(
        check_wip(
            &workflow,
            &issues,
            &second,
            &with_assigned(&second, actor),
            &roster
        )
        .is_err()
    );
    let mut future = first.clone();
    future.release = Some(version("0.9.0"));
    let issues = project(vec![future, second.clone()]);
    assert!(
        check_wip(
            &workflow,
            &issues,
            &second,
            &with_assigned(&second, actor),
            &roster
        )
        .is_ok()
    );
    workflow
        .states
        .iter_mut()
        .find(|state| state.start)
        .unwrap()
        .wip = false;
    assert_eq!(active_holder(&workflow, &first), None);
}

/* REQ-060: queue-specific fixtures explicitly configure a non-WIP start state. */
fn queued_workflow() -> crate::workflow::Workflow {
    let mut workflow = default_workflow();
    workflow
        .states
        .iter_mut()
        .find(|state| state.start)
        .unwrap()
        .wip = false;
    workflow
}
