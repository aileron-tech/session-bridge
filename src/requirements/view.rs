//! What the tools and the admin page read about requirements (REQ-044,
//! architect-1's admin API): rows, the detail, the tab's list and the trace
//! state. Pure shapes built from the domain values.
use super::{FieldChange, Requirement, Who, label::label};
use crate::issues::view::BoardProject;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A row's text: its first 100 characters.
const ROW_TEXT: usize = 100;

/// Who changed a requirement, always with a name (`user` for the user).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhoView {
    pub kind: String,
    pub name: String,
}
impl From<&Who> for WhoView {
    fn from(who: &Who) -> WhoView {
        let (kind, name) = match who {
            Who::User => ("user", "user"),
            Who::Session(name) => ("session", name.as_str()),
            Who::Import(file) => ("import", file.as_str()),
        };
        WhoView {
            kind: kind.into(),
            name: name.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryView {
    pub who: WhoView,
    pub at: u64,
    pub fields: Vec<FieldChange>,
    pub note: String,
}

/// An issue that names the requirement (read from the project's issues).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueLink {
    pub number: u32,
    pub title: String,
    pub state: String,
}

/// A place in the project's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ref {
    pub file: String,
    pub line: u32,
}

/// The last trace's state: ready, building, none or failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceState {
    pub state: String,
    pub as_of: Option<u64>,
}
impl TraceState {
    /// No trace has been built for the project yet.
    pub fn none() -> TraceState {
        TraceState {
            state: "none".into(),
            as_of: None,
        }
    }
}

/// What the trace says about one requirement.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Traced {
    pub gaps: Vec<String>,
    pub code: Vec<Ref>,
    pub tests: Vec<Ref>,
}

/// A row of a list (the tab's tree, `list_requirements`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementRow {
    pub id: String,
    /// The id and the issues naming it, `REQ-051 #6 #12` (A-1, AC-26).
    pub label: String,
    pub level: String,
    pub status: String,
    pub parent: Option<String>,
    pub derived: bool,
    pub verification: Vec<String>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    pub gaps: Vec<String>,
    pub issues: Vec<u32>,
    pub version: usize,
}
impl RequirementRow {
    pub fn new(
        req: &Requirement,
        snippet: Option<String>,
        issues: Vec<u32>,
        gaps: Vec<String>,
    ) -> RequirementRow {
        RequirementRow {
            id: req.id.to_string(),
            label: label(req.id, &issues.iter().copied().collect()),
            level: req.level.as_str().into(),
            status: req.status.as_str().into(),
            parent: req.parent.map(|p| p.to_string()),
            derived: req.derived,
            verification: methods(req),
            text: req.text.chars().take(ROW_TEXT).collect(),
            snippet,
            gaps,
            issues,
            version: req.version(),
        }
    }
}
fn methods(req: &Requirement) -> Vec<String> {
    req.methods
        .as_slice()
        .iter()
        .map(|m| m.as_str().to_owned())
        .collect()
}

/// One requirement in full (`show_requirement`, the tab's detail).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementView {
    pub id: String,
    /// The id and the issues naming it, `REQ-051 #6 #12` (A-1, AC-26).
    pub label: String,
    pub text: String,
    pub level: String,
    pub status: String,
    pub parent: Option<String>,
    pub derived: bool,
    pub verification: Vec<String>,
    pub children: Vec<String>,
    pub issues: Vec<IssueLink>,
    pub code: Vec<Ref>,
    pub tests: Vec<Ref>,
    pub gaps: Vec<String>,
    pub history: Vec<HistoryView>,
    pub version: usize,
}
impl RequirementView {
    /// `all` is the project's requirements (for the children).
    pub fn new(
        req: &Requirement,
        all: &[Requirement],
        issues: Vec<IssueLink>,
        traced: Traced,
    ) -> RequirementView {
        RequirementView {
            id: req.id.to_string(),
            label: label(req.id, &issues.iter().map(|i| i.number).collect()),
            text: req.text.clone(),
            level: req.level.as_str().into(),
            status: req.status.as_str().into(),
            parent: req.parent.map(|p| p.to_string()),
            derived: req.derived,
            verification: methods(req),
            children: all
                .iter()
                .filter(|r| r.parent == Some(req.id))
                .map(|r| r.id.to_string())
                .collect(),
            issues,
            code: traced.code,
            tests: traced.tests,
            gaps: traced.gaps,
            history: req
                .history
                .iter()
                .map(|c| HistoryView {
                    who: WhoView::from(&c.who),
                    at: c.at,
                    fields: c.fields.clone(),
                    note: c.note.clone(),
                })
                .collect(),
            version: req.version(),
        }
    }
}

/// The Requirements tab's list: the projects to choose from, the chosen
/// one's rows, and a revision that changes with any requirement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    pub projects: Vec<BoardProject>,
    pub project: PathBuf,
    pub revision: usize,
    pub rows: Vec<RequirementRow>,
    pub trace: TraceState,
}

/// The trace summary on top of the tab (AC-22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceSummary {
    pub state: String,
    pub as_of: Option<u64>,
    pub mode: Option<String>,
    pub reason: Option<String>,
    pub counts: BTreeMap<String, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
impl TraceSummary {
    pub fn none() -> TraceSummary {
        TraceSummary {
            state: "none".into(),
            as_of: None,
            mode: None,
            reason: None,
            counts: (1..=9).map(|n| (format!("G-{n}"), 0)).collect(),
            error: None,
        }
    }
}

/// `list_requirements` as a Markdown table: the id with its issues (the
/// label), level, status, parent and the text's first line.
pub fn table(rows: &[RequirementRow]) -> String {
    let mut out = String::from("| id | level | status | parent | text |\n|---|---|---|---|---|\n");
    for row in rows {
        let text = row.snippet.as_deref().unwrap_or(&row.text);
        let first = text.lines().next().unwrap_or("").replace('|', "\\|");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            row.label,
            row.level,
            row.status,
            row.parent.as_deref().unwrap_or(""),
            first
        ));
    }
    out
}
