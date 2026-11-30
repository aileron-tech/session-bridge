//! What each session works on (REQ-043 A-2): its current issue, derived
//! from the store and never declared (W-1, D-B1), the issues it holds
//! actively (W-7) and the limit of one (W-8). Pure.
use serde::{Deserialize, Serialize};

use super::{ChangeKind, Issue, IssueError, Roster, StateId, Verdict, Who, release::Kind};
use crate::workflow::{AssigneeField, Source, Workflow};

/// The roles exempt from the "no issue" warning and the WIP limit as
/// coordinators (D-B4, W-8): the root holder and the project manager.
pub const EXEMPT_ROLES: [&str; 2] = [crate::spawn::ROOT, "project-manager"];

/// Whether a session acting in `role` coordinates rather than works an
/// issue (D-B4). Root counts only for the session that holds it, which is
/// how a roster names roles (REQ-048 A-1).
pub fn is_exempt(role: Option<&str>) -> bool {
    role.is_some_and(|r| EXEMPT_ROLES.contains(&r))
}

/// A goal as a session reads it (W-10, W-11): text only, with who set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub text: String,
    pub by: Who,
}

/// A session's current issue (W-1, W-3), as `list_sessions` carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingOn {
    pub number: u32,
    pub title: String,
    pub state: StateId,
    /// The field naming the session on that issue.
    pub field: AssigneeField,
    /// The other open issues naming the session.
    pub others: usize,
    /// The issues it holds actively (W-7); above 1 only from before the
    /// limit (W-9), which the page shows as "WIP n".
    pub wip: usize,
    /// The project's goal (W-10), set by the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_goal: Option<String>,
    /// The goal of the release the issue is linked to (W-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_goal: Option<Goal>,
}

/// Whether `issue` is work a session can hold: release cards (REQ-052)
/// never are.
pub fn is_work(issue: &Issue) -> bool {
    issue.kind != Kind::Release
}

/// Whether `issue` is a fix returned by a verdict (W-1, D-B12): its last
/// move (by a session, the user or a workflow save) went into its current
/// state with result NOT PASS. Read from its history, not the state's name,
/// so a custom workflow works too.
pub fn is_returned(issue: &Issue) -> bool {
    issue
        .history
        .iter()
        .rev()
        .find(|c| matches!(c.kind, ChangeKind::Move | ChangeKind::Workflow))
        .is_some_and(|c| c.result == Some(Verdict::NotPass) && c.to.as_ref() == Some(&issue.state))
}

/// The goal of the release `issue` is linked to (W-10): none until release
/// cards carry goals (REQ-052 A-2, #49).
pub fn release_goal(_issue: &Issue, _issues: &[Issue]) -> Option<Goal> {
    None
}

/// The goal of the project's current release (W-11): the frozen one, else
/// the planning release with the lowest version order, else none; none
/// until release cards carry goals (REQ-052 A-2, #49).
pub fn current_release_goal(_issues: &[Issue]) -> Option<Goal> {
    None
}

/// The field of `state` naming the session an issue there waits on (W-2,
/// D-B2): the first field of its assignment rules when it has any; else
/// `reviewer` when a move out of it needs a mover other than the owner (a
/// reviewer's verdict), `qa_owner` when a move out of it leads into the
/// release state, and `owner` otherwise. Only transitions from the state
/// itself count, not `*open` ones.
pub fn responsible(workflow: &Workflow, state: &StateId) -> AssigneeField {
    if let Some(rule) = workflow.rules(state).first() {
        return rule.field;
    }
    let out = || {
        workflow
            .transitions
            .iter()
            .filter(move |t| matches!(&t.from, Source::State(from) if from == state))
    };
    if out().any(|t| t.guard.not_owner) {
        AssigneeField::Reviewer
    } else if workflow
        .release_state()
        .is_some_and(|release| out().any(|t| &t.to == release))
    {
        AssigneeField::QaOwner
    } else {
        AssigneeField::Owner
    }
}

/// The session `issue` waits on now when that counts as work in progress
/// (W-7, D-B6): the issue is work, open, not in the start state, its state
/// counts (`wip`), and the state's responsible field names a session.
pub fn active_holder<'a>(workflow: &Workflow, issue: &'a Issue) -> Option<&'a str> {
    let state = workflow.state(&issue.state)?;
    let counts =
        is_work(issue) && state.open && !state.start && state.wip && !workflow.is_final(&state.id);
    counts
        .then(|| issue.assignee(responsible(workflow, &issue.state)))
        .flatten()
}

/// The issues `name` holds actively, in board order (priority, number).
pub fn active<'a>(workflow: &Workflow, issues: &'a [Issue], name: &str) -> Vec<&'a Issue> {
    let mut held: Vec<&Issue> = issues
        .iter()
        .filter(|i| active_holder(workflow, i) == Some(name))
        .collect();
    held.sort_by_key(|i| (i.priority, i.number));
    held
}

/// The fields of `issue` that name `name`, in field order.
fn fields_naming(issue: &Issue, name: &str) -> Vec<AssigneeField> {
    [
        AssigneeField::Owner,
        AssigneeField::Reviewer,
        AssigneeField::QaOwner,
    ]
    .into_iter()
    .filter(|f| issue.assignee(*f) == Some(name))
    .collect()
}

/// The current issue of the session `name` (W-1, D-B11): among the open
/// work issues naming it as owner, reviewer or QA owner, first the ones it
/// holds actively (a returned fix first among them), then the ones where
/// it is the state's responsible field, then board order; a queued issue
/// never ranks above an active one. The rest are counted. `None` when it
/// holds none. `project_goal` is the project's.
pub fn working_on(
    workflow: &Workflow,
    issues: &[Issue],
    name: &str,
    project_goal: Option<&str>,
) -> Option<WorkingOn> {
    working_on_with(issues, name, project_goal, &|_| workflow)
}

/// Current work derived from each issue's pinned workflow.
pub fn working_on_with<'a>(
    issues: &[Issue],
    name: &str,
    project_goal: Option<&str>,
    workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
) -> Option<WorkingOn> {
    // Each held issue with its rank (D-B11): active, a returned fix among
    // the active ones, the responsible field; then board order.
    let mut held: Vec<((bool, bool, bool), &Issue, AssigneeField)> = issues
        .iter()
        .filter(|i| is_work(i) && workflow_for(i).is_open(&i.state))
        .filter_map(|i| {
            let fields = fields_naming(i, name);
            let responsible = responsible(workflow_for(i), &i.state);
            let active = active_holder(workflow_for(i), i) == Some(name);
            let rank = |responsible| (active, active && is_returned(i), responsible);
            if fields.contains(&responsible) {
                Some((rank(true), i, responsible))
            } else {
                fields.first().map(|f| (rank(false), i, *f))
            }
        })
        .collect();
    held.sort_by_key(|((active, returned, responsible), i, _)| {
        (!active, !returned, !responsible, i.priority, i.number)
    });
    let (_, first, field) = *held.first()?;
    Some(WorkingOn {
        number: first.number,
        title: first.title.clone(),
        state: first.state.clone(),
        field,
        others: held.len() - 1,
        wip: issues
            .iter()
            .filter(|i| active_holder(workflow_for(i), i) == Some(name))
            .count(),
        project_goal: project_goal.map(str::to_owned),
        release_goal: release_goal(first, issues),
    })
}

/// Whether the change from `before` to `next` is a verdict returning the
/// issue to the session it waits on (D-B12): it ends with a NOT PASS move
/// and leaves the state's responsible field as it was.
fn returns_by_verdict(workflow: &Workflow, before: &Issue, next: &Issue) -> bool {
    let field = responsible(workflow, &next.state);
    next.history.len() > before.history.len()
        && next
            .history
            .last()
            .is_some_and(|c| c.kind == ChangeKind::Move && c.result == Some(Verdict::NotPass))
        && before.assignee(field) == next.assignee(field)
}

/// Checks the WIP limit of one on a change from `before` to `next` (W-8,
/// W-9): when `next` gives a session an active hold it did not have on
/// `before`, that session must hold no other issue actively, unless it is
/// exempt by its role in `roster` or the change is a verdict returning the
/// issue to it (D-B12), whose excess shows as "WIP n". `issues` are the
/// project's issues as read with the change; `before` among them is
/// ignored. A refusal names the issue it already holds, first in board
/// order. Pure.
pub fn check_wip(
    workflow: &Workflow,
    issues: &[Issue],
    before: &Issue,
    next: &Issue,
    roster: &Roster,
) -> Result<(), IssueError> {
    check_wip_with(workflow, issues, before, next, roster, &|_| workflow)
}

/// WIP occupancy resolves every issue against its pinned workflow.
pub fn check_wip_with<'a>(
    workflow: &Workflow,
    issues: &[Issue],
    before: &Issue,
    next: &Issue,
    roster: &Roster,
    workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
) -> Result<(), IssueError> {
    let Some(name) = active_holder(workflow, next) else {
        return Ok(());
    };
    if active_holder(workflow, before) == Some(name)
        || is_exempt(roster.role(name))
        || returns_by_verdict(workflow, before, next)
    {
        return Ok(());
    }
    let held = issues
        .iter()
        .filter(|i| i.number != next.number && active_holder(workflow_for(i), i) == Some(name))
        .min_by_key(|i| (i.priority, i.number));
    match held {
        None => Ok(()),
        Some(held) => Err(IssueError::Wip {
            session: name.to_owned(),
            number: held.number,
            title: held.title.clone(),
        }),
    }
}

#[cfg(test)]
#[path = "working_tests.rs"]
mod tests;
