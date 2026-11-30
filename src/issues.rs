//! Issues along the SDLC (REQ-043): their fields, history and moves, each
//! move checked against the project's workflow (REQ-048). Pure: no I/O; the
//! store (`issues::store`) applies a checked change in one transaction.
pub mod board;
pub mod fields;
pub mod release;
pub mod rows;
pub mod store;
pub mod view;
pub mod working;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use std::collections::BTreeMap;

use crate::workflow::{AssignRule, AssigneeField, Workflow};
pub use crate::workflow::{StateId, Verdict, states};

/// Who made a change: the user on the admin page, or a session by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Who {
    User,
    Session(String),
}

/// What a history entry records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Create,
    Edit,
    Move,
    /// Moved because the workflow removed its state (REQ-048).
    Workflow,
}
impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Create => "create",
            ChangeKind::Edit => "edit",
            ChangeKind::Move => "move",
            ChangeKind::Workflow => "workflow",
        }
    }
}

/// One appended history entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub at: u64,
    pub who: Who,
    pub kind: ChangeKind,
    pub from: Option<StateId>,
    pub to: Option<StateId>,
    pub result: Option<Verdict>,
    pub note: String,
    pub evidence: String,
    pub commit: String,
}

/// Immutable assignment provenance; a later current assignment never replaces it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageAssignment {
    pub state: StateId,
    pub session: String,
    pub role: Option<String>,
    pub who: Who,
    pub at: u64,
}

/// An issue as stored, with its history oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u32,
    pub title: String,
    pub criteria: Vec<String>,
    pub state: StateId,
    #[serde(default)]
    pub assigned: Option<String>,
    #[serde(default)]
    pub assignment_history: Vec<StageAssignment>,
    /// Frozen pre-migration provenance, never current assignment inputs.
    #[serde(default, skip_serializing)]
    pub owner: Option<String>,
    #[serde(default, skip_serializing)]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing)]
    pub qa_owner: Option<String>,
    pub next_step: String,
    pub blocker: String,
    pub waits_for: Option<u32>,
    pub requirements: Vec<String>,
    pub priority: i64,
    pub created_at: u64,
    pub updated_at: u64,
    pub history: Vec<Change>,
    /// An issue or a release card (REQ-052); set at creation.
    #[serde(default, skip_serializing_if = "release::Kind::is_issue")]
    pub kind: release::Kind,
    /// A release card's version (REQ-052); `release_version` on the wire,
    /// since an issue view's `version` is its history length (AC-24).
    #[serde(
        default,
        rename = "release_version",
        skip_serializing_if = "Option::is_none"
    )]
    pub version: Option<release::Version>,
    /// The release an issue is linked to, by its version (REQ-052).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<release::Version>,
}
impl Issue {
    /// The version a page move carries: the history length (AC-24).
    pub fn version(&self) -> usize {
        self.history.len()
    }
    /// Append the exact current identity and acting role at a committed phase boundary.
    pub fn record_assignment(&mut self, roster: &Roster, who: Who, at: u64) {
        if let Some(session) = &self.assigned {
            self.assignment_history.push(StageAssignment {
                state: self.state.clone(),
                session: session.clone(),
                role: roster.role(session).map(str::to_owned),
                who,
                at,
            });
        }
    }
    /// Review independence uses immutable developer provenance, never current assignment.
    pub fn independent_reviewer(&self, session: &str) -> bool {
        let developers: Vec<_> = self
            .assignment_history
            .iter()
            .filter(|entry| entry.role.as_deref() == Some("developer"))
            .map(|entry| entry.session.as_str())
            .collect();
        if developers.contains(&session) {
            return false;
        }
        match self.owner.as_deref() {
            None => true,
            Some(owner) => {
                let Ok(owner) = crate::domain::SessionId::parse(owner) else {
                    return false;
                };
                if !matches!(
                    owner.provider,
                    crate::domain::Provider::Codex | crate::domain::Provider::Claude
                ) {
                    return false;
                }
                crate::domain::SessionId::parse(session).is_ok_and(|reviewer| reviewer != owner)
            }
        }
    }
    /// The session an assignee field names.
    pub fn assignee(&self, field: AssigneeField) -> Option<&str> {
        match field {
            AssigneeField::Assigned => self.assigned.as_deref(),
            AssigneeField::Owner => self.owner.as_deref(),
            AssigneeField::Reviewer => self.reviewer.as_deref(),
            AssigneeField::QaOwner => self.qa_owner.as_deref(),
        }
        .filter(|name| !name.is_empty())
    }
}

/// The live parent sessions of a project as assignment rules see them
/// (REQ-048 A-1): each name with the role it acts in (`root` only for the
/// session that holds it), taken when the change is made.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roster(BTreeMap<String, Option<String>>);
impl Roster {
    pub fn new(sessions: impl IntoIterator<Item = (String, Option<String>)>) -> Self {
        Roster(sessions.into_iter().collect())
    }
    pub fn is_live(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }
    /// `who` as a mover, with the role it acts in (none when not live).
    pub fn mover(&self, who: &Who) -> Mover {
        match who {
            Who::User => Mover::User,
            Who::Session(name) => Mover::Session {
                name: name.clone(),
                roles: self.0.get(name).cloned().flatten().into_iter().collect(),
            },
        }
    }
    /// The role a live session acts in; `None` when it acts in none or is
    /// not live.
    pub fn role(&self, name: &str) -> Option<&str> {
        self.0.get(name).and_then(|r| r.as_deref())
    }
    /// Each session with its acting role, by name.
    pub fn entries(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.0
            .iter()
            .map(|(name, role)| (name.as_str(), role.as_deref()))
    }
}

/// What a change is checked against besides the workflow: who is live.
#[derive(Debug, Clone, Copy)]
pub struct MoveContext<'a> {
    pub roster: &'a Roster,
}

/// Checks that `value` meets `rule` of `state` (REQ-048 A-1): set, a live
/// session, acting in one of the rule's roles (any, when it lists none).
/// Root meets only a rule that lists root (D-10). Pure.
pub fn check_rule(
    state: &StateId,
    rule: &AssignRule,
    value: Option<&str>,
    roster: &Roster,
) -> Result<(), IssueError> {
    let refuse = |reason: String| {
        Err(IssueError::Assignee {
            state: state.clone(),
            field: rule.field.as_str(),
            reason,
        })
    };
    let Some(name) = value else {
        return refuse("not set".into());
    };
    let Some(role) = roster.0.get(name) else {
        return refuse(format!("{name} is not a live session"));
    };
    if rule.roles.is_empty() || role.as_ref().is_some_and(|r| rule.roles.contains(r)) {
        return Ok(());
    }
    let holds = role
        .as_ref()
        .map_or_else(|| "no role".to_owned(), |r| format!("role {r}"));
    refuse(format!(
        "{name} holds {holds}, needs one of {}",
        rule.roles.join(", ")
    ))
}

/// A requested move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub to: StateId,
    pub note: String,
    pub result: Option<Verdict>,
    pub evidence: String,
    pub commit: String,
}

/// Why a change is refused; the texts are what callers read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IssueError {
    #[error("{field}: {limit}")]
    Field { field: &'static str, limit: String },
    #[error("Move {from} -> {to} is not allowed")]
    Move { from: StateId, to: StateId },
    #[error("Move {from} -> {to} needs {missing}")]
    Check {
        from: StateId,
        to: StateId,
        missing: &'static str,
    },
    #[error("Move {from} -> {to}: reviewer must not be the owner")]
    OwnReview { from: StateId, to: StateId },
    #[error("Move {from} -> {to} needs role: one of {roles}")]
    Role {
        from: StateId,
        to: StateId,
        roles: String,
    },
    #[error("State {state} needs {field}: {reason}")]
    Assignee {
        state: StateId,
        field: &'static str,
        reason: String,
    },
    /// A release rule refused it (REQ-052); the text says which and why.
    #[error("{0}")]
    Release(String),
    /// A change would give `session` a second active issue (REQ-043 A-2
    /// W-8); it already holds `number` actively.
    #[error(
        "WIP 1: {session} already works on #{number} {title}; unassign it there or move #{number} back to a queue state first"
    )]
    Wip {
        session: String,
        number: u32,
        title: String,
    },
    #[error("Issue #{0} not found")]
    NotFound(u32),
    #[error("Issue #{0} cannot wait for itself")]
    WaitsForItself(u32),
    #[error("search: {0}")]
    Query(&'static str),
}

/// Who moves an issue: the user on the admin page, or a session with the
/// roles it holds (REQ-026).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mover {
    User,
    Session { name: String, roles: Vec<String> },
}
impl Mover {
    /// `who` holding `roles` (ignored for the user, who holds no role).
    pub fn new(who: Who, roles: Vec<String>) -> Self {
        match who {
            Who::User => Mover::User,
            Who::Session(name) => Mover::Session { name, roles },
        }
    }
    pub fn who(&self) -> Who {
        match self {
            Mover::User => Who::User,
            Mover::Session { name, .. } => Who::Session(name.clone()),
        }
    }
}

/// Checks a move against the workflow's transitions and the guard of the
/// one it takes (AC-2, AC-3; REQ-048 AC-3, AC-4), then the target state's
/// assignment rules, for every mover and transition (REQ-048 A-1, D-11).
/// Pure.
pub fn check_move_in(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    change: &Move,
    context: &MoveContext,
) -> Result<(), IssueError> {
    check_guard(workflow, issue, mover, change)?;
    assignment_after_move(workflow, issue, mover, &change.to, context)?;
    Ok(())
}

/// Complete the current phase before choosing its one next assignment.
fn assignment_after_move(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    to: &StateId,
    context: &MoveContext,
) -> Result<Option<String>, IssueError> {
    let publishing = workflow.release_state() == Some(to);
    let reopening = !workflow.is_open(&issue.state) && workflow.is_open(to);
    if let Mover::Session { name, roles } = mover {
        let cancellation = !workflow.is_open(to)
            && !publishing
            && roles
                .iter()
                .any(|role| role == "project-manager" || role == "root");
        if !publishing && !reopening && !cancellation && issue.assigned.as_deref() != Some(name) {
            return Err(IssueError::Assignee {
                state: issue.state.clone(),
                field: "assigned",
                reason: "only the current assigned agent can complete this phase".into(),
            });
        }
        let phase = if publishing { to } else { &issue.state };
        if !cancellation {
            for rule in workflow.rules(phase) {
                if !rule.roles.is_empty() && !rule.roles.iter().any(|role| roles.contains(role)) {
                    return Err(IssueError::Role {
                        from: issue.state.clone(),
                        to: to.clone(),
                        roles: rule.roles.join(", "),
                    });
                }
            }
        }
        if publishing {
            for rule in workflow.rules(to) {
                check_rule(to, rule, Some(name), context.roster)?;
            }
            return Ok(Some(name.clone()));
        }
    }
    if reopening {
        return Ok(None);
    }
    let Some(assigned) = issue.assigned.as_deref() else {
        return Ok(None);
    };
    let fits = workflow
        .rules(to)
        .iter()
        .all(|rule| check_rule(to, rule, Some(assigned), context.roster).is_ok());
    Ok(fits.then(|| assigned.to_owned()))
}

/// [`check_move_in`] with no live session, for the tests of workflows
/// without assignment rules (REQ-043, REQ-048).
#[cfg(test)]
pub fn check_move(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    change: &Move,
) -> Result<(), IssueError> {
    let roster = Roster::default();
    check_move_in(
        workflow,
        issue,
        mover,
        change,
        &MoveContext { roster: &roster },
    )
}

/// The transition and its guard.
fn check_guard(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    change: &Move,
) -> Result<(), IssueError> {
    let (from, to) = (&issue.state, &change.to);
    let Some(guard) = workflow.guard(from, to) else {
        return Err(IssueError::Move {
            from: from.clone(),
            to: to.clone(),
        });
    };
    fields::check_long_text("note", &change.note)?;
    fields::check_long_text("evidence", &change.evidence)?;
    fields::check_line("commit", &change.commit, fields::COMMIT_MAX)?;
    let need = |missing| {
        Err(IssueError::Check {
            from: from.clone(),
            to: to.clone(),
            missing,
        })
    };
    if change.note.trim().is_empty() {
        return need(guard.note_label.as_str());
    }
    match guard.result {
        Some(Verdict::Pass) if change.result != Some(Verdict::Pass) => return need("result PASS"),
        Some(Verdict::NotPass) if change.result != Some(Verdict::NotPass) => {
            return need("result NOT PASS");
        }
        _ => {}
    }
    if guard.evidence && change.evidence.trim().is_empty() {
        return need("evidence");
    }
    if guard.commit && change.commit.trim().is_empty() {
        return need("commit");
    }
    if guard.criteria && issue.criteria.is_empty() {
        return need("acceptance criteria");
    }
    if guard.owner && issue.assigned.is_none() {
        return need("assigned");
    }
    if guard.not_owner
        && let Mover::Session { name, .. } = mover
        && !issue.independent_reviewer(name)
    {
        return Err(IssueError::OwnReview {
            from: from.clone(),
            to: to.clone(),
        });
    }
    if let Mover::Session { roles, .. } = mover
        && !guard.roles.is_empty()
        && !guard.roles.iter().any(|r| roles.contains(r))
    {
        return Err(IssueError::Role {
            from: from.clone(),
            to: to.clone(),
            roles: guard.roles.join(", "),
        });
    }
    Ok(())
}

/// [`apply_move_in`] with no live session, for the tests of workflows
/// without assignment rules (REQ-043, REQ-048).
#[cfg(test)]
pub fn apply_move(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    change: Move,
    at: u64,
) -> Result<Issue, IssueError> {
    let roster = Roster::default();
    apply_move_in(
        workflow,
        issue,
        mover,
        change,
        at,
        &MoveContext { roster: &roster },
    )
}

/// The issue after a checked move, with its history entry. Pure.
pub fn apply_move_in(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    change: Move,
    at: u64,
    context: &MoveContext,
) -> Result<Issue, IssueError> {
    check_move_in(workflow, issue, mover, &change, context)?;
    let mut next = issue.clone();
    next.record_assignment(context.roster, mover.who(), at);
    next.assigned = assignment_after_move(workflow, issue, mover, &change.to, context)?;
    next.history.push(Change {
        at,
        who: mover.who(),
        kind: ChangeKind::Move,
        from: Some(issue.state.clone()),
        to: Some(change.to.clone()),
        result: change.result,
        note: change.note,
        evidence: change.evidence,
        commit: change.commit,
    });
    next.state = change.to;
    next.record_assignment(context.roster, mover.who(), at);
    next.updated_at = at;
    Ok(next)
}

/// The note of the edit a page move records for its assignees.
pub const ASSIGNED_FOR_THE_MOVE: &str = "assigned for the move";

/// The user's page move with the assignees it sets (REQ-048 A-1, D-11):
/// `assign` is applied first as the user's edit (each name a live session),
/// then the move is checked on the edited issue: its guard, then the target
/// state's rules. The current state's rules are not checked: the issue
/// never rests there with the new values. Two history entries, the edit
/// then the move; no assignees, the move alone. Pure.
pub fn assign_and_move(
    workflow: &Workflow,
    issue: &Issue,
    assign: &fields::Assignees,
    change: Move,
    at: u64,
    context: &MoveContext,
) -> Result<Issue, IssueError> {
    let edited = if assign.is_empty() {
        issue.clone()
    } else {
        let live = |name: &str| context.roster.is_live(name);
        let fields = fields::Context {
            exists: &|_| false,
            live: &live,
        };
        let edit = fields::Edit {
            assigned: assign.assigned.clone(),
            note: ASSIGNED_FOR_THE_MOVE.to_owned(),
            ..fields::Edit::default()
        };
        fields::edit(issue, edit, Who::User, at, &fields)?
    };
    if let Some(Some(assigned)) = &assign.assigned {
        for rule in workflow.rules(&change.to) {
            check_rule(&change.to, rule, Some(assigned), context.roster)?;
        }
    }
    apply_move_in(workflow, &edited, &Mover::User, change, at, context)
}

/// The issue moved to `to` by the user's workflow save, because its state
/// was removed (REQ-048 AC-7), with its one `workflow` entry. Pure.
pub fn move_by_workflow(issue: &Issue, to: StateId, at: u64) -> Issue {
    let mut next = issue.clone();
    next.history.push(Change {
        at,
        who: Who::User,
        kind: ChangeKind::Workflow,
        from: Some(issue.state.clone()),
        to: Some(to.clone()),
        result: None,
        note: format!("workflow changed: {} removed", issue.state),
        evidence: String::new(),
        commit: String::new(),
    });
    next.state = to;
    next.updated_at = at;
    next
}

#[cfg(test)]
#[path = "issues/guard_tests.rs"]
mod guard_tests;
#[cfg(test)]
#[path = "issues/rules_tests.rs"]
mod rules_tests;
#[cfg(test)]
#[path = "issues_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "issues/phase_tests.rs"]
mod phase_tests;
