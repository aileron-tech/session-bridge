//! What issue calls answer (REQ-043): the shapes the MCP tools and the
//! admin page's Issues tab read. Pure.
use super::release::{Kind, ReleaseState, ReleaseStatus, Version};
use super::{Issue, StateId};
use crate::workflow::{AssignRule, Workflow};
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
    /// The same moves with their target's label and what each needs
    /// (REQ-048 AC-9).
    pub moves: Vec<MoveView>,
    /// A release card's linked issues, progress and blockers (REQ-052).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_status: Option<ReleaseStatus>,
    /// The linked requirements as the admin page shows them (REQ-043 A-1):
    /// set by the admin call only; MCP's `show_issue` keeps the bare ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requirement_links: Vec<RequirementLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook: Option<Box<crate::delivery::Playbook>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handoffs: Vec<crate::issues::store::Handoff>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ready_steps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_warning: Option<String>,
}
/// The states a move from `issue`'s state may go to: the workflow's, or a
/// release card's release states (REQ-052).
fn targets(workflow: &Workflow, issue: &Issue) -> Vec<StateId> {
    moves(workflow, issue).into_iter().map(|m| m.to).collect()
}

/// A move the workflow allows from an issue's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveView {
    pub to: StateId,
    pub label: String,
    /// What the move needs besides its note: `result PASS`, `evidence`,
    /// `not owner`, `roles: reviewer`, ...
    pub guard: Vec<String>,
    /// Who the target state needs assigned (REQ-048 A-1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AssignRule>,
}
fn moves(workflow: &Workflow, issue: &Issue) -> Vec<MoveView> {
    if issue.kind == Kind::Release {
        let Some(from) = ReleaseState::of(&issue.state) else {
            return Vec::new();
        };
        return from
            .targets()
            .iter()
            .map(|to| MoveView {
                to: to.id(),
                label: to.as_str().to_owned(),
                guard: to.needs(from),
                rules: Vec::new(),
            })
            .collect();
    }
    workflow
        .targets(&issue.state)
        .into_iter()
        .map(|(to, guard)| MoveView {
            to: to.clone(),
            label: workflow
                .state(to)
                .map_or_else(|| to.to_string(), |s| s.label.clone()),
            guard: guard.items(),
            rules: workflow.rules(to).to_vec(),
        })
        .collect()
}

/// A state of the project's workflow, as the board's lanes show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateView {
    pub id: StateId,
    pub label: String,
    pub start: bool,
    pub open: bool,
    #[serde(rename = "final")]
    pub is_final: bool,
    /// Who an issue here must be assigned to (REQ-048 A-1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AssignRule>,
    /// The state releases put issues into (REQ-052).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release: bool,
    /// Whether issues here count toward work in progress (REQ-043 A-2 D-B7).
    pub wip: bool,
}
impl StateView {
    /// The workflow's states in board order.
    pub fn all(workflow: &Workflow) -> Vec<StateView> {
        workflow
            .states
            .iter()
            .map(|s| StateView {
                id: s.id.clone(),
                label: s.label.clone(),
                start: s.start,
                open: s.open,
                is_final: workflow.is_final(&s.id),
                rules: s.rules.clone(),
                release: s.release,
                wip: s.wip,
            })
            .collect()
    }
}
impl IssueView {
    pub fn new(workflow: &Workflow, issue: Issue, blocked: bool) -> Self {
        Self {
            version: issue.version(),
            allowed_targets: targets(workflow, &issue),
            moves: moves(workflow, &issue),
            issue,
            blocked,
            release_status: None,
            requirement_links: Vec::new(),
            playbook: None,
            handoffs: Vec::new(),
            ready_steps: Vec::new(),
            export_warning: None,
        }
    }
}

/// A requirement an issue links, for the issue's cross-reference section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequirementLink {
    pub id: String,
    /// The id as REQ-044's labels will show it (#19); the bare id until then.
    pub label: String,
    /// The requirement's status and text; absent when the project's
    /// requirements do not hold the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// One row of the Issues tab's List (REQ-043 A-1, AC-34).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListRow {
    pub number: u32,
    pub title: String,
    pub state: StateId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qa_owner: Option<String>,
    pub requirements: Vec<String>,
    /// The requirement ids as REQ-044's labels show them (#19); the bare
    /// ids until then.
    pub requirement_labels: Vec<String>,
    /// The version of the release card the issue is linked to (REQ-052).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Version>,
    /// Unix seconds of the last change.
    pub updated: u64,
    pub blocked: bool,
    /// For a search: the words around the match, matched words in `[` `]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}
impl ListRow {
    pub fn new(issue: &Issue, blocked: bool, snippet: Option<String>) -> Self {
        Self {
            number: issue.number,
            title: issue.title.clone(),
            state: issue.state.clone(),
            owner: issue.owner.clone(),
            reviewer: issue.reviewer.clone(),
            qa_owner: issue.qa_owner.clone(),
            requirements: issue.requirements.clone(),
            requirement_labels: issue.requirements.clone(),
            release: issue.release.clone(),
            updated: issue.updated_at,
            blocked,
            snippet,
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
    /// A release card, its version, and an issue's release (REQ-052).
    #[serde(default, skip_serializing_if = "Kind::is_issue")]
    pub kind: Kind,
    #[serde(
        default,
        rename = "release_version",
        skip_serializing_if = "Option::is_none"
    )]
    pub version: Option<Version>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Version>,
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
            kind: issue.kind,
            version: issue.version.clone(),
            release: issue.release.clone(),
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
    /// The reviewer and QA owner, shown on the card with the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qa_owner: Option<String>,
    pub requirements: Vec<String>,
    /// The release this issue is linked to (REQ-052).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<Version>,
    pub blocked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for: Option<u32>,
    pub priority: i64,
    pub version: usize,
    /// Empty on a read-only board.
    pub allowed_targets: Vec<StateId>,
    /// Empty on a read-only board.
    pub moves: Vec<MoveView>,
}
impl Card {
    pub fn new(workflow: &Workflow, issue: &Issue, blocked: bool, read_only: bool) -> Self {
        Self {
            number: issue.number,
            title: issue.title.clone(),
            state: issue.state.clone(),
            owner: issue.owner.clone(),
            reviewer: issue.reviewer.clone(),
            qa_owner: issue.qa_owner.clone(),
            requirements: issue.requirements.clone(),
            release: issue.release.clone(),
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
            moves: if read_only {
                Vec::new()
            } else {
                moves(workflow, issue)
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
    /// The workflow's states in lane order (REQ-048).
    pub states: Vec<StateView>,
    /// The live sessions the assignment rules see, each with its acting
    /// role (REQ-048 A-1); empty on a read-only board.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roster: Vec<RosterEntry>,
    /// The release cards, shown above the lanes (REQ-052 D-8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub releases: Vec<ReleaseRow>,
    /// The project goal the user set (REQ-043 A-2 W-10), text only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal: Option<String>,
}

/// A release card in the board's band and `list_issues` (REQ-052).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRow {
    pub number: u32,
    pub title: String,
    pub version: Version,
    pub state: ReleaseState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub linked: usize,
    pub ready: usize,
    pub released: usize,
    pub reopened: usize,
    pub blockers: Vec<String>,
    /// The card's version for a page move (its history length, AC-24).
    pub card_version: usize,
}
impl ReleaseRow {
    /// The release cards among `issues` with their progress, by number;
    /// final ones only with `include_final`.
    pub fn all(workflow: &Workflow, issues: &[Issue], include_final: bool) -> Vec<ReleaseRow> {
        Self::all_with(workflow, issues, include_final, &|_| workflow, &|_| true)
    }
    pub fn all_with<'a>(
        workflow: &'a Workflow,
        issues: &[Issue],
        include_final: bool,
        workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
        delivery_ready: &dyn Fn(&Issue) -> bool,
    ) -> Vec<ReleaseRow> {
        issues
            .iter()
            .filter_map(|card| {
                let status = super::release::status_with(
                    workflow,
                    card,
                    issues,
                    workflow_for,
                    delivery_ready,
                )?;
                (include_final || !status.state.is_final()).then(|| ReleaseRow {
                    number: card.number,
                    title: card.title.clone(),
                    version: status.version,
                    state: status.state,
                    owner: card.owner.clone(),
                    linked: status.linked.len(),
                    ready: status.ready,
                    released: status.released,
                    reopened: status.reopened,
                    blockers: status.blockers,
                    card_version: card.version(),
                })
            })
            .collect()
    }
}

/// A live session of the project as the assignment rules see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterEntry {
    pub name: String,
    pub role: Option<String>,
}
impl RosterEntry {
    pub fn all(roster: &super::Roster) -> Vec<RosterEntry> {
        roster
            .entries()
            .map(|(name, role)| RosterEntry {
                name: name.to_owned(),
                role: role.map(str::to_owned),
            })
            .collect()
    }
}
