//! What issue calls answer (REQ-043): the shapes the MCP tools and the
//! admin page's Issues tab read. Pure.
use super::{Issue, StateId};
use crate::workflow::Workflow;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One issue with its blocker mark and version (`show_issue`, a change's
/// answer, the page's open card).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueView {
    #[serde(flatten)]
    pub issue: Issue,
    pub blocked: bool,
    pub version: usize,
    /// Where a move may go from here.
    pub allowed_targets: Vec<StateId>,
}
/// The states a move from `issue`'s state may go to.
fn targets(workflow: &Workflow, issue: &Issue) -> Vec<StateId> {
    workflow
        .targets(&issue.state)
        .into_iter()
        .map(|(to, _)| to.clone())
        .collect()
}
impl IssueView {
    pub fn new(workflow: &Workflow, issue: Issue, blocked: bool) -> Self {
        Self {
            version: issue.version(),
            allowed_targets: targets(workflow, &issue),
            issue,
            blocked,
        }
    }
}

/// One row of `list_issues`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRow {
    pub number: u32,
    pub title: String,
    pub state: StateId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub next_step: String,
    pub blocker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<u32>,
    pub blocked: bool,
    pub priority: i64,
    pub requirements: Vec<String>,
    /// The words around a search match, matched words in `[` `]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}
impl IssueRow {
    pub fn new(issue: &Issue, blocked: bool, snippet: Option<String>) -> Self {
        Self {
            number: issue.number,
            title: issue.title.clone(),
            state: issue.state.clone(),
            owner: issue.owner.clone(),
            next_step: issue.next_step.clone(),
            blocker: issue.blocker.clone(),
            waits_for: issue.waits_for,
            blocked,
            priority: issue.priority,
            requirements: issue.requirements.clone(),
            snippet,
        }
    }
}

/// A project the Issues tab can show.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BoardProject {
    pub folder: PathBuf,
    pub name: String,
    pub id: String,
    /// Its folder no longer exists: the board is read-only (AC-9c).
    pub missing: bool,
}

/// A card on the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub number: u32,
    pub title: String,
    pub state: StateId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub requirements: Vec<String>,
    pub blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<u32>,
    pub priority: i64,
    pub version: usize,
    /// Empty on a read-only board.
    pub allowed_targets: Vec<StateId>,
}
impl Card {
    pub fn new(workflow: &Workflow, issue: &Issue, blocked: bool, read_only: bool) -> Self {
        Self {
            number: issue.number,
            title: issue.title.clone(),
            state: issue.state.clone(),
            owner: issue.owner.clone(),
            requirements: issue.requirements.clone(),
            blocked,
            blocker: (!issue.blocker.trim().is_empty()).then(|| issue.blocker.clone()),
            waits_for: issue.waits_for,
            priority: issue.priority,
            version: issue.version(),
            allowed_targets: if read_only {
                Vec::new()
            } else {
                targets(workflow, issue)
            },
        }
    }
}

/// The Issues tab's board of one project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub projects: Vec<BoardProject>,
    pub project: PathBuf,
    /// Changes whenever any issue of the project changes (the sum of the
    /// versions), so the page knows when to read again.
    pub revision: usize,
    pub closed_count: usize,
    pub cards: Vec<Card>,
}
