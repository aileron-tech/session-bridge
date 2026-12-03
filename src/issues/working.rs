//! What each session works on (REQ-043 A-2): its current issue, derived
//! from the store and never declared (W-1, D-B1), the issues it holds
//! actively (W-7) and the limit of one (W-8). Pure.
use serde::{Deserialize, Serialize};

use super::{
    ChangeKind, Issue, IssueError, Roster, StateId, Verdict, Who,
    release::{Kind, active_release},
};
use crate::workflow::{AssigneeField, Workflow};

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
/// unique lowest-priority planning release, else none; none
/// until release cards carry goals (REQ-052 A-2, #49).
pub fn current_release_goal(_issues: &[Issue]) -> Option<Goal> {
    None
}

/// Current responsibility is the single assignment (REQ-060). Legacy fields
/// remain provenance and never supply implicit current ownership.
pub fn responsible(_workflow: &Workflow, _state: &StateId) -> AssigneeField {
    AssigneeField::Assigned
}

/// The session `issue` waits on now when that counts as work in progress
/// (W-7, D-B6): the issue is work, open, its state
/// counts (`wip`), and assigned names a session. This is stage eligibility;
/// callers with project rows additionally apply active-release selection.
pub fn active_holder<'a>(workflow: &Workflow, issue: &'a Issue) -> Option<&'a str> {
    let state = workflow.state(&issue.state)?;
    let counts = is_work(issue) && state.open && state.wip && !workflow.is_final(&state.id);
    counts
        .then(|| issue.assignee(responsible(workflow, &issue.state)))
        .flatten()
}

/// The issues `name` holds actively, in board order (priority, number).
pub fn active<'a>(workflow: &Workflow, issues: &'a [Issue], name: &str) -> Vec<&'a Issue> {
    let Ok(release) = active_release(issues) else {
        return Vec::new();
    };
    let mut held: Vec<&Issue> = issues
        .iter()
        .filter(|i| {
            i.release.as_ref() == Some(&release.version) && active_holder(workflow, i) == Some(name)
        })
        .collect();
    held.sort_by_key(|i| (i.priority, i.number));
    held
}

/// A release switch must not activate queued duplicate holds (REQ-060).
/// The store supplies before/after project rows in the same transaction. An
/// unchanged selection preserves existing excess; ties still refuse starts.
pub fn check_release_selection<'a>(
    before: &[Issue],
    after: &[Issue],
    roster: &Roster,
    workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
) -> Result<(), IssueError> {
    let Ok(selected) = active_release(after) else {
        return Ok(());
    };
    if active_release(before).is_ok_and(|old| old.version == selected.version) {
        return Ok(());
    }
    let mut candidates: Vec<&Issue> = after
        .iter()
        .filter(|issue| is_work(issue) && issue.release.as_ref() == Some(&selected.version))
        .collect();
    candidates.sort_by_key(|issue| (issue.priority, issue.number));
    let mut held = std::collections::BTreeMap::new();
    for issue in candidates {
        let Some(name) = active_holder(workflow_for(issue), issue) else {
            continue;
        };
        if is_exempt(roster.role(name)) {
            continue;
        }
        if let Some(previous) = held.insert(name, issue) {
            return Err(IssueError::Wip {
                session: name.to_owned(),
                number: previous.number,
                title: previous.title.clone(),
            });
        }
    }
    Ok(())
}

/// The current issue of the session `name` (W-1, D-B11): among the open
/// work issues assigned to it, first selected-release active work (a returned
/// fix first), then selected-release queued work, then future-release work
/// in board order; a queued issue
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
    let selected = active_release(issues).ok();
    let current = |issue: &Issue| {
        selected
            .as_ref()
            .is_some_and(|release| issue.release.as_ref() == Some(&release.version))
    };
    let mut held: Vec<((bool, bool, bool), &Issue)> = issues
        .iter()
        .filter(|issue| {
            is_work(issue)
                && workflow_for(issue).is_open(&issue.state)
                && issue.assignee(AssigneeField::Assigned) == Some(name)
        })
        .map(|issue| {
            let active = current(issue) && active_holder(workflow_for(issue), issue) == Some(name);
            (
                (active, active && is_returned(issue), current(issue)),
                issue,
            )
        })
        .collect();
    held.sort_by_key(|((active, returned, current), issue)| {
        (!active, !returned, !current, issue.priority, issue.number)
    });
    let (_, first) = *held.first()?;
    Some(WorkingOn {
        number: first.number,
        title: first.title.clone(),
        state: first.state.clone(),
        field: AssigneeField::Assigned,
        others: held.len() - 1,
        wip: held.iter().filter(|((active, _, _), _)| *active).count(),
        project_goal: project_goal.map(str::to_owned),
        release_goal: release_goal(first, issues),
    })
}

/// An independent NOT PASS return to a previous developer or the previous
/// holder of the exact destination stage. Assignment never replaces provenance.
fn returns_by_verdict(_workflow: &Workflow, before: &Issue, next: &Issue) -> bool {
    let Some(assigned) = next.assignee(AssigneeField::Assigned) else {
        return false;
    };
    next.history.len() > before.history.len()
        && next.history.last().is_some_and(|c| {
            c.kind == ChangeKind::Move
                && c.result == Some(Verdict::NotPass)
                && c.to.as_ref() == Some(&next.state)
                && !matches!(&c.who, Who::Session(actor) if actor == assigned)
        })
        && before.assignment_history.iter().any(|entry| {
            entry.session == assigned
                && (entry.role.as_deref() == Some("developer") || entry.state == next.state)
        })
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
    if before.state == next.state
        && before.release == next.release
        && before.assignee(AssigneeField::Assigned) == next.assignee(AssigneeField::Assigned)
    {
        return Ok(());
    }
    let selected = active_release(issues)?;
    let Some(release) = &next.release else {
        return Err(IssueError::Release(
            "Assign a release before starting work".into(),
        ));
    };
    if release != &selected.version {
        if before.state != next.state {
            return Err(IssueError::Release(format!(
                "Release {release} is queued; active release is {}",
                selected.version
            )));
        }
        return Ok(());
    }
    if (before.release.as_ref() == Some(&selected.version)
        && active_holder(workflow, before) == Some(name))
        || is_exempt(roster.role(name))
        || returns_by_verdict(workflow, before, next)
    {
        return Ok(());
    }
    let held = issues
        .iter()
        .filter(|i| {
            i.number != next.number
                && i.release.as_ref() == Some(&selected.version)
                && active_holder(workflow_for(i), i) == Some(name)
        })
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
