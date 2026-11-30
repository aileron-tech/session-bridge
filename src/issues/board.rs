//! Listing issues (REQ-043): the default open list in board order, the
//! filters, the blocker mark, the Markdown table agents read, and the
//! search query built from words only. Pure.
use super::{Issue, IssueError, StateId};
use crate::workflow::Workflow;

/// What `list_issues` narrows by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub state: Option<StateId>,
    pub assigned: Option<String>,
    pub blocked: Option<bool>,
    /// Adds issues in states that are not open (released and closed).
    pub include_closed: bool,
    /// Issues (the default) or release cards (REQ-052).
    pub kind: Option<super::release::Kind>,
    /// Only those linked to this release (REQ-052).
    pub release: Option<super::release::Version>,
}
impl Filter {
    /// Whether `issue`, with its blocker mark, passes.
    pub fn admits(&self, workflow: &Workflow, issue: &Issue, blocked: bool) -> bool {
        let kind = self.kind.unwrap_or_default();
        let open = match issue.kind {
            super::release::Kind::Issue => workflow.is_open(&issue.state),
            super::release::Kind::Release => {
                super::release::ReleaseState::of(&issue.state).is_some_and(|s| !s.is_final())
            }
        };
        issue.kind == kind
            && self
                .release
                .as_ref()
                .is_none_or(|r| issue.release.as_ref() == Some(r))
            && (self.include_closed || open)
            && self.state.as_ref().is_none_or(|s| s == &issue.state)
            && self
                .assigned
                .as_ref()
                .is_none_or(|o| issue.assigned.as_ref() == Some(o))
            && self.blocked.is_none_or(|b| b == blocked)
    }
}

/// The blocker mark (AC-6): blocker text, or waiting for an issue in an
/// open state (neither released nor closed by default). `state_of` gives
/// another issue's state.
pub fn is_blocked(
    workflow: &Workflow,
    issue: &Issue,
    state_of: &dyn Fn(u32) -> Option<StateId>,
) -> bool {
    !issue.blocker.trim().is_empty()
        || issue
            .waits_for
            .is_some_and(|n| state_of(n).is_some_and(|s| workflow.is_open(&s)))
}

/// The state of issue `number` among `issues`.
pub fn state_of(issues: &[Issue], number: u32) -> Option<StateId> {
    issues
        .iter()
        .find(|i| i.number == number)
        .map(|i| i.state.clone())
}

/// The issues `filter` admits, in board order: priority, then number.
pub fn list<'a>(
    workflow: &Workflow,
    issues: &'a [Issue],
    filter: &Filter,
) -> Vec<(&'a Issue, bool)> {
    list_with(issues, filter, &|_| workflow)
}

/// Resolve open and dependency states using their respective issue snapshots.
pub fn is_blocked_with<'a>(
    issue: &Issue,
    issues: &[Issue],
    workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
) -> bool {
    !issue.blocker.trim().is_empty()
        || issue.waits_for.is_some_and(|n| {
            issues
                .iter()
                .find(|i| i.number == n)
                .is_some_and(|i| workflow_for(i).is_open(&i.state))
        })
}

pub fn list_with<'a, 'w>(
    issues: &'a [Issue],
    filter: &Filter,
    workflow_for: &dyn Fn(&Issue) -> &'w Workflow,
) -> Vec<(&'a Issue, bool)> {
    let mut rows: Vec<(&Issue, bool)> = issues
        .iter()
        .map(|i| (i, is_blocked_with(i, issues, workflow_for)))
        .filter(|(i, blocked)| filter.admits(workflow_for(i), i, *blocked))
        .collect();
    rows.sort_by_key(|(i, _)| (i.priority, i.number));
    rows
}

/// A table cell: `|` and line breaks escaped, so a row stays one row.
fn cell(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "\\n")
        .replace(['\n', '\r'], "\\n")
}

/// The Markdown table `issue | state | assigned | next step | blocker` (AC-14).
pub fn table(rows: &[super::view::IssueRow]) -> String {
    let mut out =
        String::from("| issue | state | assigned | next step | blocker |\n|---|---|---|---|---|\n");
    for row in rows {
        let mut blocker = row.blocker.clone();
        if let Some(n) = row.waits_for.filter(|_| row.blocked) {
            if !blocker.is_empty() {
                blocker.push_str("; ");
            }
            blocker.push_str(&format!("waits for #{n}"));
        }
        out.push_str(&format!(
            "| #{} {} | {} | {} | {} | {} |\n",
            row.number,
            cell(&row.title),
            row.state,
            cell(row.assigned.as_deref().unwrap_or("")),
            cell(&row.next_step),
            cell(&blocker),
        ));
    }
    out
}

pub const QUERY_MAX: usize = 500;
pub const QUERY_WORDS: usize = 32;
pub const LIMIT_DEFAULT: usize = 20;
pub const LIMIT_MAX: usize = 100;

/// The FTS5 query for a search text: its runs of letters and digits, each
/// quoted as an FTS5 string, joined with OR. Quotes, operators and keywords
/// are only ever searched as words. Refused: more than 500 characters, more
/// than 32 words, or no word.
pub fn fts_query(text: &str) -> Result<String, IssueError> {
    if text.chars().count() > QUERY_MAX {
        return Err(IssueError::Query("at most 500 characters"));
    }
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return Err(IssueError::Query("no word to search for"));
    }
    if words.len() > QUERY_WORDS {
        return Err(IssueError::Query("at most 32 words"));
    }
    Ok(words
        .iter()
        .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR "))
}

/// A `limit` for a search or list: default 20, at most 100.
pub fn limit(requested: Option<usize>) -> Result<usize, IssueError> {
    match requested {
        None => Ok(LIMIT_DEFAULT),
        Some(n) if (1..=LIMIT_MAX).contains(&n) => Ok(n),
        Some(_) => Err(IssueError::Query("limit is 1 to 100")),
    }
}
