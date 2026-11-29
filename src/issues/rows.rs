//! The Issues tab's List (REQ-043 A-1, AC-33..AC-40): every issue of a
//! project, closed and released ones included (D-A1), narrowed by state,
//! owner, requirement and release, ordered by search rank or newest first or
//! a column, in pages of 100 (D-A3). Release cards (REQ-052) are not rows.
//! Pure: the store gives the issues and, for a search, the ranked matches
//! with their snippets.
use super::release::Version;
use super::view::ListRow;
use super::{Issue, IssueError, StateId};
use crate::workflow::Workflow;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Rows per page (D-A3: the `list_issues` limit).
pub const PAGE: usize = 100;

/// A column the List sorts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    Number,
    Title,
    State,
    Owner,
    Reviewer,
    QaOwner,
    Release,
    Updated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sort {
    pub col: Column,
    pub dir: Direction,
}

/// Who owns the listed issues: a session name, or none ("-" on the wire).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnerFilter {
    Named(String),
    Nobody,
}
impl OwnerFilter {
    pub fn parse(text: &str) -> Self {
        if text == "-" {
            Self::Nobody
        } else {
            Self::Named(text.to_owned())
        }
    }
}

/// What the List narrows by, combined with each other and the search (AND).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowFilter {
    /// Any of these states; empty: every state.
    pub states: Vec<StateId>,
    pub owner: Option<OwnerFilter>,
    /// Issues that link this requirement id.
    pub requirement: Option<String>,
    /// Issues linked to this release version (REQ-052), or `Some(None)`
    /// for issues linked to none ("No release").
    pub release: Option<Option<String>>,
}
impl RowFilter {
    /// A requirement filter takes an id only (REQ-044's form).
    pub fn check(&self) -> Result<(), IssueError> {
        match &self.requirement {
            Some(id) if !super::fields::is_requirement(id) => Err(IssueError::Query(
                "a requirement filter is an id of the form REQ-<3 or more digits>",
            )),
            _ => Ok(()),
        }
    }

    fn admits(&self, issue: &Issue) -> bool {
        (self.states.is_empty() || self.states.contains(&issue.state))
            && match &self.owner {
                None => true,
                Some(OwnerFilter::Nobody) => issue.owner.is_none(),
                Some(OwnerFilter::Named(name)) => issue.owner.as_deref() == Some(name),
            }
            && self
                .requirement
                .as_ref()
                .is_none_or(|id| issue.requirements.contains(id))
            && match &self.release {
                None => true,
                Some(None) => issue.release.is_none(),
                Some(Some(version)) => issue
                    .release
                    .as_ref()
                    .is_some_and(|r| r.as_str() == version),
            }
    }
}

/// One page of rows, with the count before paging.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowsPage {
    pub rows: Vec<ListRow>,
    pub total: usize,
    pub page: usize,
    pub pages: usize,
}

/// The rows of a project's List. `ranked` holds a search's matches, best
/// first, each with its snippet; without a search every issue is listed
/// newest first (created, descending; then the higher number), as the
/// issue history (AC-37 as amended). A column sort reorders what the
/// search and the filters kept (stable, so ties keep that order), empty
/// values last both ways. A page past the last gives the last page.
pub fn select(
    workflow: &Workflow,
    issues: &[Issue],
    ranked: Option<&[(u32, String)]>,
    filter: &RowFilter,
    sort: Option<Sort>,
    page: usize,
    blocked: &dyn Fn(&Issue) -> bool,
) -> RowsPage {
    let mut kept: Vec<(&Issue, Option<&str>)> = match ranked {
        Some(matches) => matches
            .iter()
            .filter_map(|(number, snippet)| {
                issues
                    .iter()
                    .find(|i| i.number == *number)
                    .map(|i| (i, Some(snippet.as_str())))
            })
            .collect(),
        None => {
            let mut all: Vec<(&Issue, Option<&str>)> = issues.iter().map(|i| (i, None)).collect();
            all.sort_by_key(|(i, _)| std::cmp::Reverse((i.created_at, i.number)));
            all
        }
    };
    // A release card is the release itself, not a row (AC-34).
    kept.retain(|(i, _)| i.kind.is_issue() && filter.admits(i));
    if let Some(sort) = sort {
        kept.sort_by(|(a, _), (b, _)| compare(workflow, sort, a, b));
    }
    let total = kept.len();
    let pages = total.div_ceil(PAGE).max(1);
    let page = page.min(pages - 1);
    let rows = kept
        .into_iter()
        .skip(page * PAGE)
        .take(PAGE)
        .map(|(issue, snippet)| ListRow::new(issue, blocked(issue), snippet.map(str::to_owned)))
        .collect();
    RowsPage {
        rows,
        total,
        page,
        pages,
    }
}

/// Two issues by a column: present values by the direction, an empty value
/// after every present one.
fn compare(workflow: &Workflow, sort: Sort, a: &Issue, b: &Issue) -> Ordering {
    let order = |x: Ordering| match sort.dir {
        Direction::Asc => x,
        Direction::Desc => x.reverse(),
    };
    let text = |x: Option<&str>, y: Option<&str>| match (x, y) {
        (Some(x), Some(y)) => order(x.to_lowercase().cmp(&y.to_lowercase())),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    };
    let position = |s: &StateId| workflow.states.iter().position(|d| &d.id == s);
    match sort.col {
        Column::Number => order(a.number.cmp(&b.number)),
        Column::Title => order(a.title.to_lowercase().cmp(&b.title.to_lowercase())),
        Column::State => match (position(&a.state), position(&b.state)) {
            (Some(x), Some(y)) => order(x.cmp(&y)),
            // A state the workflow no longer has sorts as empty.
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        },
        Column::Owner => text(a.owner.as_deref(), b.owner.as_deref()),
        Column::Reviewer => text(a.reviewer.as_deref(), b.reviewer.as_deref()),
        Column::QaOwner => text(a.qa_owner.as_deref(), b.qa_owner.as_deref()),
        Column::Release => match (&a.release, &b.release) {
            (Some(x), Some(y)) => order(version_order(x, y)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        },
        Column::Updated => order(a.updated_at.cmp(&b.updated_at)),
    }
}

/// Two release versions in semver precedence: the dotted parts in turn,
/// numbers as numbers (0.7.0 before 0.10.0) and below words, a shorter
/// version before a longer one it begins (1.0 before 1.0.1); a pre-release
/// (`1.0.0-rc.1`) before its release; build metadata (`+...`) ignored.
fn version_order(a: &Version, b: &Version) -> Ordering {
    fn split(version: &str) -> (&str, Option<&str>) {
        let version = version.split_once('+').map_or(version, |(v, _)| v);
        match version.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (version, None),
        }
    }
    fn dotted(a: &str, b: &str) -> Ordering {
        // A number by its length without leading zeros, then its digits:
        // no overflow for any length.
        let key = |part: &str| {
            if !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()) {
                let digits = part.trim_start_matches('0');
                (false, digits.len(), digits.to_owned())
            } else {
                (true, 0, part.to_lowercase())
            }
        };
        a.split('.').map(key).cmp(b.split('.').map(key))
    }
    let (a_core, a_pre) = split(a.as_str());
    let (b_core, b_pre) = split(b.as_str());
    dotted(a_core, b_core).then_with(|| match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => dotted(x, y),
    })
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
