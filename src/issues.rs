//! Issues along the SDLC (REQ-043): their fields, history and moves, each
//! move checked against the project's workflow (REQ-048). Pure: no I/O; the
//! store (`issues::store`) applies a checked change in one transaction.
pub mod board;
pub mod fields;
pub mod store;
pub mod view;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::workflow::Workflow;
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

/// An issue as stored, with its history oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: u32,
    pub title: String,
    pub criteria: Vec<String>,
    pub state: StateId,
    pub owner: Option<String>,
    pub reviewer: Option<String>,
    pub qa_owner: Option<String>,
    pub next_step: String,
    pub blocker: String,
    pub waits_for: Option<u32>,
    pub requirements: Vec<String>,
    pub priority: i64,
    pub created_at: u64,
    pub updated_at: u64,
    pub history: Vec<Change>,
}
impl Issue {
    /// The version a page move carries: the history length (AC-24).
    pub fn version(&self) -> usize {
        self.history.len()
    }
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
/// one it takes (AC-2, AC-3; REQ-048 AC-3, AC-4). Pure.
pub fn check_move(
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
    if guard.owner && issue.owner.is_none() {
        return need("owner");
    }
    if guard.not_owner
        && let (Mover::Session { name, .. }, Some(owner)) = (mover, &issue.owner)
        && name == owner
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

/// The issue after a checked move, with its history entry. Pure.
pub fn apply_move(
    workflow: &Workflow,
    issue: &Issue,
    mover: &Mover,
    change: Move,
    at: u64,
) -> Result<Issue, IssueError> {
    check_move(workflow, issue, mover, &change)?;
    let mut next = issue.clone();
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
    next.updated_at = at;
    Ok(next)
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
#[path = "issues_tests.rs"]
mod tests;
