//! Current developer-attempt evidence, kept separately from assignment history.
use super::{Issue, Mover, StateId, Workflow};
use crate::domain::{Provider, SessionId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub configuration_version: u64,
    pub revision: String,
    pub attempt_version: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Evidence {
    Unknown,
    Known { actors: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub history_position: usize,
    pub attempt: usize,
    pub state: StateId,
    pub source: Option<Source>,
    pub evidence: Evidence,
}

fn native(value: &str) -> bool {
    SessionId::parse(value)
        .is_ok_and(|id| matches!(id.provider, Provider::Codex | Provider::Claude))
}

pub(super) fn developer_phase(workflow: &Workflow, state: &StateId) -> bool {
    workflow
        .rules(state)
        .iter()
        .any(|rule| rule.roles.iter().any(|role| role == "developer"))
}

impl Issue {
    pub(super) fn has_current_author(&self) -> bool {
        self.authorship.last().is_some_and(|event| matches!(&event.evidence,
            Evidence::Known { actors } if !actors.is_empty() && actors.iter().all(|actor| native(actor))))
    }
    pub(super) fn authorship_position(&self) -> usize {
        self.authorship
            .last()
            .map_or(self.history.len(), |event| event.history_position)
    }

    pub fn independent_reviewer(&self, session: &str) -> bool {
        native(session)
            && self.authorship.last().is_some_and(|event| {
                matches!(&event.evidence, Evidence::Known { actors } if !actors.is_empty()
                && actors.iter().all(|author| native(author) && author != session))
            })
    }

    /// A new revision/attempt cannot inherit an older proof. Old evidence stays.
    pub(super) fn invalidate_authorship(&mut self) {
        let position = self.history.len();
        self.authorship.push(Event {
            history_position: position,
            attempt: self.authorship.len(),
            state: self.state.clone(),
            source: None,
            evidence: Evidence::Unknown,
        });
    }

    pub(super) fn record_author(&mut self, actor: &str, source: Option<Source>) {
        if !native(actor) {
            self.invalidate_authorship();
            return;
        }
        // Attempt IDs are positions in this append-only evidence log. Mixing
        // issue-history positions with these IDs could join unrelated attempts.
        let attempt = self.authorship.last().map_or(0, |event| event.attempt);
        let mut actors: Vec<String> = self
            .authorship
            .iter()
            .filter(|event| event.attempt == attempt)
            .filter_map(|event| match &event.evidence {
                Evidence::Known { actors } => Some(actors),
                Evidence::Unknown => None,
            })
            .flatten()
            .cloned()
            .collect();
        actors.push(actor.to_owned());
        actors.sort();
        actors.dedup();
        self.authorship.push(Event {
            history_position: self.history.len(),
            attempt,
            state: self.state.clone(),
            source,
            evidence: Evidence::Known { actors },
        });
    }

    pub(super) fn record_phase_author(&mut self, workflow: &Workflow, mover: &Mover, to: &StateId) {
        let from_developer = developer_phase(workflow, &self.state);
        let to_developer = developer_phase(workflow, to);
        if from_developer {
            // Explicit playbook execution supplies its own source-bound proof.
            let has_steps = workflow
                .delivery
                .iter()
                .any(|step| step.state == self.state);
            if !has_steps {
                if let Mover::Session { name, roles } = mover
                    && roles.iter().any(|role| role == "developer")
                    && self.assigned.as_deref() == Some(name.as_str())
                {
                    self.record_author(name, None);
                } else {
                    self.invalidate_authorship();
                }
            }
        } else if to_developer {
            self.invalidate_authorship();
            if let Some(event) = self.authorship.last_mut() {
                event.state = to.clone();
            }
        }
    }
}
