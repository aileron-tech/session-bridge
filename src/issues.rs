//! Issues along the SDLC (REQ-043): the states, the moves between them and
//! their exit checks. Pure: no I/O; the store (`issues::store`) applies a
//! checked change in one transaction.
pub mod board;
pub mod fields;
pub mod store;
pub mod view;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Where an issue is in the SDLC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Defined,
    InProgress,
    Review,
    Fix,
    Qa,
    Released,
    Closed,
}
impl State {
    /// All states in SDLC (board lane) order.
    pub const ALL: [State; 7] = [
        State::Defined,
        State::InProgress,
        State::Review,
        State::Fix,
        State::Qa,
        State::Released,
        State::Closed,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            State::Defined => "defined",
            State::InProgress => "in-progress",
            State::Review => "review",
            State::Fix => "fix",
            State::Qa => "qa",
            State::Released => "released",
            State::Closed => "closed",
        }
    }
    pub fn parse(text: &str) -> Option<State> {
        State::ALL.into_iter().find(|s| s.as_str() == text)
    }
    /// Open issues are listed by default: neither released nor closed.
    pub fn is_open(self) -> bool {
        !matches!(self, State::Released | State::Closed)
    }
    /// The states a move from this one may go to.
    pub fn targets(self) -> Vec<State> {
        let mut to = match self {
            State::Defined => vec![State::InProgress],
            State::InProgress => vec![State::Review],
            State::Review => vec![State::Qa, State::Fix],
            State::Fix => vec![State::Review],
            State::Qa => vec![State::Released, State::Fix],
            State::Released => vec![State::Fix],
            State::Closed => vec![],
        };
        if self != State::Closed {
            to.push(State::Closed);
        }
        to
    }
}
impl std::fmt::Display for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A review or QA result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    NotPass,
}
impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::NotPass => "not_pass",
        }
    }
    pub fn parse(text: &str) -> Option<Verdict> {
        [Verdict::Pass, Verdict::NotPass]
            .into_iter()
            .find(|v| v.as_str() == text)
    }
}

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
}
impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeKind::Create => "create",
            ChangeKind::Edit => "edit",
            ChangeKind::Move => "move",
        }
    }
}

/// One appended history entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub at: u64,
    pub who: Who,
    pub kind: ChangeKind,
    pub from: Option<State>,
    pub to: Option<State>,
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
    pub state: State,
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
    pub to: State,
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
    Move { from: State, to: State },
    #[error("Move {from} -> {to} needs {missing}")]
    Check {
        from: State,
        to: State,
        missing: &'static str,
    },
    #[error("Move {from} -> {to}: reviewer must not be the owner")]
    OwnReview { from: State, to: State },
    #[error("Issue #{0} not found")]
    NotFound(u32),
    #[error("Issue #{0} cannot wait for itself")]
    WaitsForItself(u32),
    #[error("search: {0}")]
    Query(&'static str),
}

/// Checks a move against the allowed table and its exit check (AC-2, AC-3).
/// Pure.
pub fn check_move(issue: &Issue, who: &Who, change: &Move) -> Result<(), IssueError> {
    let (from, to) = (issue.state, change.to);
    if !from.targets().contains(&to) {
        return Err(IssueError::Move { from, to });
    }
    fields::check_long_text("note", &change.note)?;
    fields::check_long_text("evidence", &change.evidence)?;
    fields::check_line("commit", &change.commit, fields::COMMIT_MAX)?;
    let need = |missing| Err(IssueError::Check { from, to, missing });
    if change.note.trim().is_empty() {
        return need(if to == State::Closed {
            "reason"
        } else {
            "note"
        });
    }
    match (from, to) {
        (State::Defined, State::InProgress) => {
            if issue.criteria.is_empty() {
                return need("acceptance criteria");
            }
            if issue.owner.is_none() {
                return need("owner");
            }
        }
        (State::Review, State::Qa) => {
            if change.result != Some(Verdict::Pass) {
                return need("result PASS");
            }
            if change.evidence.trim().is_empty() {
                return need("evidence");
            }
            if let (Who::Session(name), Some(owner)) = (who, &issue.owner)
                && name == owner
            {
                return Err(IssueError::OwnReview { from, to });
            }
        }
        (State::Review | State::Qa | State::Released, State::Fix)
            if change.result != Some(Verdict::NotPass) =>
        {
            return need("result NOT PASS");
        }
        (State::Qa, State::Released) => {
            if change.result != Some(Verdict::Pass) {
                return need("result PASS");
            }
            if change.evidence.trim().is_empty() {
                return need("evidence");
            }
            if change.commit.trim().is_empty() {
                return need("commit");
            }
        }
        _ => {}
    }
    Ok(())
}

/// The issue after a checked move, with its history entry. Pure.
pub fn apply_move(issue: &Issue, who: Who, change: Move, at: u64) -> Result<Issue, IssueError> {
    check_move(issue, &who, &change)?;
    let mut next = issue.clone();
    next.history.push(Change {
        at,
        who,
        kind: ChangeKind::Move,
        from: Some(issue.state),
        to: Some(change.to),
        result: change.result,
        note: change.note,
        evidence: change.evidence,
        commit: change.commit,
    });
    next.state = change.to;
    next.updated_at = at;
    Ok(next)
}

#[cfg(test)]
#[path = "issues_tests.rs"]
mod tests;
