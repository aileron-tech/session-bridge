//! Declarative, version-bound issue execution (REQ-059). Pure domain operations.
use crate::workflow::{AssigneeField, StateId, Workflow};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod operations;
mod validation;
pub use operations::{adopt, apply, assignment_changed, check_move, enter_stage};
pub use validation::validate;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    pub label: String,
    pub state: StateId,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default = "required")]
    pub required: bool,
    #[serde(default)]
    pub independent_of_owner: bool,
    pub assignee: AssigneeField,
}
fn required() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Playbook {
    pub configuration: Workflow,
    pub configuration_version: u64,
    pub version: u64,
    pub generation: u64,
    pub source_revision: Option<String>,
    pub steps: Vec<StepState>,
    pub events: Vec<Event>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepState {
    pub id: String,
    pub execution: Execution,
    pub approval_hold: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum Execution {
    Pending,
    Running {
        attempt_version: u64,
        actor: String,
        source_revision: String,
    },
    Passed {
        evidence: String,
    },
    Failed {
        evidence: String,
    },
    Blocked {
        kind: BlockerKind,
        reason: String,
    },
    Skipped {
        reason: String,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    Product,
    Environment,
    Approval,
    Scheduling,
    ReleaseOrder,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    NotPass,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub version: u64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub note: String,
    pub configuration_version: u64,
    pub generation: u64,
    pub source_revision: Option<String>,
    pub operation: Option<Action>,
    pub configuration: Option<Workflow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Operation {
    pub expected_version: u64,
    #[serde(flatten)]
    pub action: Action,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    SetRevision {
        revision: String,
    },
    Start {
        step: String,
        generation: u64,
        configuration_version: u64,
        source_revision: String,
        target_session_id: String,
    },
    Complete {
        step: String,
        attempt_version: u64,
        source_revision: String,
        result: Outcome,
        evidence: String,
    },
    Block {
        step: String,
        attempt_version: Option<u64>,
        kind: BlockerKind,
        reason: String,
    },
    Retry {
        step: String,
        reason: String,
    },
    ReleaseHold {
        step: String,
    },
    Interrupt {
        step: String,
        attempt_version: u64,
        reason: String,
    },
    Skip {
        step: String,
        reason: String,
    },
    Adopt {
        configuration_version: u64,
    },
}

/// Trusted adapter context, never deserialized from a caller's operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Admin,
    Session {
        id: String,
        name: String,
        roles: Vec<String>,
    },
}
impl Actor {
    pub fn id(&self) -> &str {
        match self {
            Self::Admin => "user",
            Self::Session { id, .. } => id,
        }
    }
    pub fn is_admin(&self) -> bool {
        matches!(self, Self::Admin)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub actor: Actor,
    pub state: StateId,
    pub owner_session: Option<String>,
    pub assignees: BTreeMap<AssigneeField, String>,
    /// Existing issue holding/WIP checks, evaluated by the transaction owner.
    pub can_work: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("playbook version changed; read the issue again")]
    Conflict,
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Refused(String),
}

pub fn initialize(configuration: Workflow, configuration_version: u64, at: i64) -> Playbook {
    let steps = configuration
        .delivery
        .iter()
        .map(|s| StepState {
            id: s.id.clone(),
            execution: Execution::Pending,
            approval_hold: None,
        })
        .collect();
    let snapshot = configuration.clone();
    Playbook {
        configuration,
        configuration_version,
        version: 0,
        generation: 0,
        source_revision: None,
        steps,
        events: vec![Event {
            version: 0,
            at,
            actor: "system".into(),
            configuration_version,
            generation: 0,
            source_revision: None,
            operation: None,
            configuration: Some(snapshot),
            action: "initialize".into(),
            note: "Initialize without historical execution evidence".into(),
        }],
    }
}

pub fn ready_steps(book: &Playbook, state: &StateId) -> Vec<String> {
    book.configuration
        .delivery
        .iter()
        .filter(|s| &s.state == state && is_ready(book, s))
        .map(|s| s.id.clone())
        .collect()
}
fn is_ready(book: &Playbook, step: &Step) -> bool {
    book.source_revision.is_some()
        && book
            .steps
            .iter()
            .find(|s| s.id == step.id)
            .is_some_and(|s| s.approval_hold.is_none() && matches!(s.execution, Execution::Pending))
        && step.depends_on.iter().all(|id| {
            book.steps.iter().find(|s| &s.id == id).is_some_and(|s| {
                s.approval_hold.is_none() && matches!(s.execution, Execution::Passed { .. })
            })
        })
}
pub fn assigned_target<'a>(step: &Step, context: &'a Context) -> Option<&'a str> {
    context.assignees.get(&step.assignee).map(String::as_str)
}
fn text_valid(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value
            .chars()
            .any(|c| (c.is_control() && c != '\n' && c != '\t') || crate::text::is_format(c))
}
fn record(book: &mut Playbook, actor: &str, action: &str, note: &str, at: i64) {
    book.version += 1;
    book.events.push(Event {
        version: book.version,
        at,
        actor: actor.to_owned(),
        action: action.to_owned(),
        configuration_version: book.configuration_version,
        generation: book.generation,
        source_revision: book.source_revision.clone(),
        operation: None,
        configuration: None,
        note: note.to_owned(),
    });
}

#[cfg(test)]
mod tests;
