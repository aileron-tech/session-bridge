//! Transactional delivery state and derived exports (REQ-059).
use super::*;
use crate::delivery::{self, Actor, Context as DeliveryContext, Operation, Playbook};
use serde::{Deserialize, Serialize};

pub(super) const SCHEMA_V5: &str = r#"
CREATE TABLE delivery_meta (id INTEGER PRIMARY KEY CHECK(id=1), initialized INTEGER NOT NULL);
INSERT INTO delivery_meta VALUES(1,0);
CREATE TABLE playbooks (number INTEGER PRIMARY KEY REFERENCES issues(number), json TEXT NOT NULL);
CREATE TABLE delivery_events (number INTEGER NOT NULL REFERENCES issues(number), version INTEGER NOT NULL, json TEXT NOT NULL, PRIMARY KEY(number,version));
CREATE TRIGGER delivery_events_no_update BEFORE UPDATE ON delivery_events BEGIN SELECT RAISE(ABORT, 'delivery events are append-only'); END;
CREATE TRIGGER delivery_events_no_delete BEFORE DELETE ON delivery_events BEGIN SELECT RAISE(ABORT, 'delivery events are append-only'); END;
CREATE TABLE delivery_outbox (
 id INTEGER PRIMARY KEY, number INTEGER NOT NULL REFERENCES issues(number), generation INTEGER NOT NULL,
 step TEXT NOT NULL, configuration_version INTEGER NOT NULL, source_revision TEXT NOT NULL,
 sender TEXT NOT NULL, target TEXT NOT NULL, state TEXT NOT NULL, message_id TEXT,
 UNIQUE(number,generation,step,target)
);
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    pub id: i64,
    pub number: u32,
    pub generation: u64,
    pub step: String,
    pub configuration_version: u64,
    pub source_revision: String,
    pub sender: String,
    pub target: String,
    pub state: String,
    pub message_id: Option<String>,
}

fn delivery_error(error: impl std::fmt::Display) -> Refusal {
    Refusal::Delivery(error.to_string())
}
fn actor_who(actor: &Actor) -> Who {
    match actor {
        Actor::Admin => Who::User,
        Actor::Session { id, .. } => Who::Session(id.clone()),
    }
}

impl IssueStore {
    pub(super) fn initialize_delivery(&mut self) -> Result<(), Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let initialized: bool = tx
            .query_row(
                "SELECT initialized FROM delivery_meta WHERE id=1",
                [],
                |r| r.get(0),
            )
            .map_err(sql)?;
        let issues = Self::of_kind(&tx, Kind::Issue)?;
        if !initialized {
            let configuration = Self::read_workflow(&tx)?;
            for issue in &issues {
                let playbook = delivery::initialize(
                    configuration.workflow.clone(),
                    configuration.version,
                    stored_time(issue.updated_at).map_err(sql)?,
                );
                Self::write_playbook(&tx, issue.number, &playbook, None)?;
            }
            tx.execute("UPDATE delivery_meta SET initialized=1 WHERE id=1", [])
                .map_err(sql)?;
        } else {
            for issue in &issues {
                Self::read_playbook(&tx, issue.number)?;
            }
        }
        // Dispatch crossed the transport boundary without a stored receipt.
        tx.execute(
            "UPDATE delivery_outbox SET state='uncertain' WHERE state='dispatching'",
            [],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)
    }

    pub(super) fn read_playbook(db: &Connection, number: u32) -> Result<Playbook, Refusal> {
        let json: Option<String> = db
            .query_row(
                "SELECT json FROM playbooks WHERE number=?1",
                [number],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        let json = json.ok_or_else(|| {
            delivery_error(format!("Issue #{number} has no initialized playbook"))
        })?;
        serde_json::from_str(&json)
            .map_err(|e| delivery_error(format!("Invalid playbook for #{number}: {e}")))
    }

    pub(super) fn write_playbook(
        db: &Connection,
        number: u32,
        next: &Playbook,
        before: Option<&Playbook>,
    ) -> Result<(), Refusal> {
        let json = serde_json::to_string(next).map_err(delivery_error)?;
        db.execute("INSERT INTO playbooks(number,json) VALUES(?1,?2) ON CONFLICT(number) DO UPDATE SET json=excluded.json", params![number,json]).map_err(sql)?;
        for event in next
            .events
            .iter()
            .skip(before.map_or(0, |b| b.events.len()))
        {
            let json = serde_json::to_string(event).map_err(delivery_error)?;
            db.execute(
                "INSERT INTO delivery_events(number,version,json) VALUES(?1,?2,?3)",
                params![number, stored_time(event.version).map_err(sql)?, json],
            )
            .map_err(sql)?;
        }
        Ok(())
    }

    pub(super) fn sync_delivery(
        db: &Connection,
        next: &Issue,
        before: Option<&Issue>,
    ) -> Result<(), Refusal> {
        if next.kind == Kind::Release {
            return Ok(());
        }
        match before {
            None => {
                let saved = Self::read_workflow(db)?;
                let playbook = delivery::initialize(
                    saved.workflow,
                    saved.version,
                    stored_time(next.updated_at).map_err(sql)?,
                );
                Self::write_playbook(db, next.number, &playbook, None)
            }
            Some(before) if before.state != next.state || before.assigned != next.assigned => {
                let playbook = Self::read_playbook(db, next.number)?;
                if before.assigned != next.assigned
                    && playbook
                        .steps
                        .iter()
                        .any(|step| matches!(step.execution, delivery::Execution::Running { .. }))
                {
                    return Err(delivery_error(
                        "Interrupt running work before changing assignment",
                    ));
                }
                let actor = next
                    .history
                    .last()
                    .map(|h| who_parts(&h.who).1)
                    .unwrap_or("system");
                let entered = if before.state != next.state {
                    delivery::enter_stage(
                        &playbook,
                        &next.state,
                        actor,
                        "Issue stage changed",
                        stored_time(next.updated_at).map_err(sql)?,
                    )
                } else {
                    delivery::assignment_changed(
                        &playbook,
                        actor,
                        "Issue assignment changed",
                        stored_time(next.updated_at).map_err(sql)?,
                    )
                    .map_err(delivery_error)?
                };
                if before.assigned != next.assigned {
                    db.execute("UPDATE delivery_outbox SET state='superseded' WHERE number=?1 AND state IN ('pending','unresolved')", [next.number]).map_err(sql)?;
                }
                Self::write_playbook(db, next.number, &entered, Some(&playbook))
            }
            Some(_) => Ok(()),
        }
    }

    pub fn playbook(&self, number: u32) -> Result<Playbook, Refusal> {
        Self::read_playbook(&self.db, number)
    }

    pub(super) fn workflow_for(db: &Connection, issue: &Issue) -> Result<Workflow, Refusal> {
        if issue.kind == Kind::Release {
            return Ok(Self::read_workflow(db)?.workflow);
        }
        Ok(Self::read_playbook(db, issue.number)?.configuration)
    }

    pub fn workflow_for_issue(&self, number: u32) -> Result<Workflow, Refusal> {
        Self::workflow_for(&self.db, &self.get(number)?)
    }

    /// The dispatcher and Start share the same pinned phase/dependency checks.
    pub fn check_delivery_readiness(&self, number: u32, actor: &Actor) -> Result<(), Refusal> {
        Self::delivery_readiness_in(&self.db, &self.get(number)?, actor)
    }

    fn delivery_readiness_in(db: &Connection, issue: &Issue, actor: &Actor) -> Result<(), Refusal> {
        let all = Self::all_in(db)?;
        let snapshots: BTreeMap<u32, Workflow> = all
            .iter()
            .map(|other| Self::workflow_for(db, other).map(|workflow| (other.number, workflow)))
            .collect::<Result<_, _>>()?;
        if board::is_blocked_with(issue, &all, &|other| &snapshots[&other.number]) {
            return Err(delivery_error(
                "Issue is blocked or its dependency is still open",
            ));
        }
        if let Actor::Session { id, roles, .. } = actor {
            let workflow = snapshots
                .get(&issue.number)
                .ok_or(IssueError::NotFound(issue.number))?;
            for rule in workflow.rules(&issue.state) {
                if issue.assignee(rule.field) != Some(id.as_str())
                    || (!rule.roles.is_empty()
                        && !rule.roles.iter().any(|role| roles.contains(role)))
                {
                    return Err(delivery_error(
                        "Assigned agent no longer meets the pinned phase role",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn update_playbook(
        &mut self,
        number: u32,
        operation: &Operation,
        context: &DeliveryContext,
        note: &str,
        at: u64,
    ) -> Result<Issue, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let issue = Self::read_issue(&tx, number)
            .map_err(sql)?
            .ok_or(IssueError::NotFound(number))?;
        let before = Self::read_playbook(&tx, number)?;
        if issue.state != context.state {
            return Err(delivery_error("Issue stage changed; read it again"));
        }
        if let Actor::Session {
            id: name, roles, ..
        } = &context.actor
        {
            match &operation.action {
                delivery::Action::Start { step, .. } => {
                    Self::delivery_readiness_in(&tx, &issue, &context.actor)?;
                    let mut all = Self::of_kind(&tx, Kind::Issue)?;
                    all.extend(Self::of_kind(&tx, Kind::Release)?);
                    let active = super::release::active_release(&all)?;
                    if issue.release.as_ref() != Some(&active.version) {
                        return Err(delivery_error("Issue is queued outside the active release"));
                    }
                    let definition = before
                        .configuration
                        .delivery
                        .iter()
                        .find(|s| &s.id == step)
                        .ok_or_else(|| delivery_error("Unknown step"))?;
                    if definition.independent_of_owner && !issue.independent_reviewer(name) {
                        return Err(delivery_error(format!(
                            "Reviewer independence requires verified current developer authorship at history position {}",
                            issue.authorship_position(),
                        )));
                    }
                    if issue.assignee(definition.assignee) != Some(name.as_str()) {
                        return Err(delivery_error(
                            "Only the currently assigned agent can claim this step",
                        ));
                    }
                    for other in Self::of_kind(&tx, Kind::Issue)? {
                        if roles.iter().any(|r| working::is_exempt(Some(r)))
                            || other.release.as_ref() != Some(&active.version)
                            || other.number == issue.number
                        {
                            continue;
                        }
                        let workflow = Self::workflow_for(&tx, &other)?;
                        let running = if workflow
                            .state(&other.state)
                            .is_some_and(|state| state.open && state.wip)
                        {
                            Self::read_playbook(&tx, other.number)?.steps.iter().any(|step| {
                                matches!(&step.execution, delivery::Execution::Running { actor, .. } if actor == name)
                            })
                        } else {
                            false
                        };
                        if working::active_holder(&workflow, &other) == Some(name.as_str())
                            || running
                        {
                            return Err(delivery_error(format!(
                                "{name} already holds issue #{}",
                                other.number
                            )));
                        }
                    }
                }
                delivery::Action::SetRevision { .. }
                    if issue.assigned.as_deref() != Some(name.as_str()) =>
                {
                    return Err(delivery_error(
                        "Only the current assigned developer can bind its source revision",
                    ));
                }
                _ => {}
            }
        }
        let at_signed = stored_time(at).map_err(sql)?;
        let next = match &operation.action {
            delivery::Action::Adopt {
                configuration_version,
            } => {
                let saved = Self::read_workflow(&tx)?;
                if saved.version != *configuration_version {
                    return Err(Refusal::WorkflowConflict {
                        current: saved.version,
                    });
                }
                if saved.workflow.state(&issue.state).is_none() {
                    return Err(delivery_error(
                        "Current stage is absent from the selected workflow",
                    ));
                }
                delivery::adopt(
                    &before,
                    saved.workflow,
                    saved.version,
                    operation.expected_version,
                    &context.actor,
                    note,
                    at_signed,
                )
                .map_err(delivery_error)?
            }
            _ => delivery::apply(&before, operation, context, note, at_signed)
                .map_err(delivery_error)?,
        };
        Self::write_playbook(&tx, number, &next, Some(&before))?;
        let mut updated = issue.clone();
        updated.updated_at = at;
        updated.history.push(Change {
            at,
            who: actor_who(&context.actor),
            kind: ChangeKind::Edit,
            from: None,
            to: None,
            result: None,
            note: format!("Playbook: {note}"),
            evidence: String::new(),
            commit: String::new(),
        });
        match &operation.action {
            delivery::Action::SetRevision { .. } | delivery::Action::Adopt { .. } => {
                updated.invalidate_authorship()
            }
            delivery::Action::Retry { step, .. }
                if before.configuration.delivery.iter().any(|definition| {
                    &definition.id == step
                        && crate::issues::authorship::developer_phase(
                            &before.configuration,
                            &definition.state,
                        )
                }) =>
            {
                updated.invalidate_authorship();
            }
            delivery::Action::Complete {
                step,
                attempt_version,
                source_revision,
                result: delivery::Outcome::Pass,
                ..
            } if before.configuration.delivery.iter().any(|definition| {
                &definition.id == step
                    && crate::issues::authorship::developer_phase(
                        &before.configuration,
                        &definition.state,
                    )
            }) =>
            {
                if let Actor::Session { id, roles, .. } = &context.actor
                    && roles.iter().any(|role| role == "developer")
                {
                    updated.record_author(
                        id,
                        Some(crate::issues::authorship::Source {
                            configuration_version: before.configuration_version,
                            revision: source_revision.clone(),
                            attempt_version: Some(*attempt_version),
                        }),
                    );
                }
            }
            _ => {}
        }
        Self::write(&tx, &updated, Some(&issue)).map_err(sql)?;
        Self::queue_ready(&tx, number, &next, context)?;
        #[cfg(test)]
        if self.fail_before_commit {
            return Err(unreadable("fault injected before commit"));
        }
        tx.commit().map_err(sql)?;
        Ok(updated)
    }

    /// Agent move and its exact-target successor intents commit together.
    pub fn move_issue_with_delivery(
        &mut self,
        number: u32,
        change: Move,
        mover: Mover,
        at: u64,
        roster: &Roster,
        context: &DeliveryContext,
    ) -> Result<Issue, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let before = Self::read_issue(&tx, number)
            .map_err(sql)?
            .ok_or(IssueError::NotFound(number))?;
        if before.state != context.state {
            return Err(delivery_error("Issue stage changed"));
        }
        let (next, others) = Self::plan_move(
            &tx,
            &before,
            &mover,
            change,
            at,
            roster,
            &fields::Assignees::default(),
        )?;
        Self::write(&tx, &next, Some(&before)).map_err(sql)?;
        Self::sync_delivery(&tx, &next, Some(&before))?;
        for other in &others {
            let old = Self::read_issue(&tx, other.number)
                .map_err(sql)?
                .ok_or(IssueError::NotFound(other.number))?;
            Self::write(&tx, other, Some(&old)).map_err(sql)?;
            Self::sync_delivery(&tx, other, Some(&old))?;
        }
        if next.kind == Kind::Issue {
            let book = Self::read_playbook(&tx, number)?;
            let next_context = DeliveryContext {
                state: next.state.clone(),
                ..context.clone()
            };
            Self::queue_ready(&tx, number, &book, &next_context)?;
        }
        #[cfg(test)]
        if self.fail_before_commit {
            return Err(unreadable("fault injected before commit"));
        }
        tx.commit().map_err(sql)?;
        Ok(next)
    }

    pub(super) fn queue_ready(
        db: &Connection,
        number: u32,
        playbook: &Playbook,
        context: &DeliveryContext,
    ) -> Result<(), Refusal> {
        Self::queue_ready_step(db, number, playbook, context, None)
    }

    fn queue_ready_step(
        db: &Connection,
        number: u32,
        playbook: &Playbook,
        context: &DeliveryContext,
        only_step: Option<&str>,
    ) -> Result<(), Refusal> {
        let issue = Self::read_issue(db, number)
            .map_err(sql)?
            .ok_or(IssueError::NotFound(number))?;
        let releases = Self::of_kind(db, Kind::Release)?;
        let active = super::release::active_release(&releases)
            .ok()
            .is_some_and(|card| issue.release.as_ref() == Some(&card.version));
        let sender = context.actor.id();
        let Some(revision) = &playbook.source_revision else {
            return Ok(());
        };
        for id in delivery::ready_steps(playbook, &context.state) {
            if only_step.is_some_and(|wanted| wanted != id) {
                continue;
            }
            let Some(step) = playbook
                .configuration
                .delivery
                .iter()
                .find(|s| s.id.as_str() == id)
            else {
                continue;
            };
            let target = context
                .assignees
                .get(&step.assignee)
                .filter(|id| active && issue.assigned.as_ref() == Some(*id))
                .map(String::as_str)
                .unwrap_or("");
            db.execute("UPDATE delivery_outbox SET state='superseded' WHERE number=?1 AND generation=?2 AND step=?3 AND state='pending' AND target<>?4", params![number,stored_time(playbook.generation).map_err(sql)?,id,target]).map_err(sql)?;
            if target == sender {
                db.execute("UPDATE delivery_outbox SET state='superseded' WHERE number=?1 AND generation=?2 AND step=?3 AND state='unresolved'", params![number,stored_time(playbook.generation).map_err(sql)?,id]).map_err(sql)?;
                continue;
            }
            let state = if target.is_empty() {
                "unresolved"
            } else {
                "pending"
            };
            if !target.is_empty() {
                db.execute("UPDATE delivery_outbox SET state='superseded' WHERE number=?1 AND generation=?2 AND step=?3 AND state='unresolved'", params![number,stored_time(playbook.generation).map_err(sql)?,id]).map_err(sql)?;
            }
            db.execute("INSERT OR IGNORE INTO delivery_outbox(number,generation,step,configuration_version,source_revision,sender,target,state) SELECT ?1,?2,?3,?4,?5,?6,?7,?8 WHERE NOT EXISTS(SELECT 1 FROM delivery_outbox WHERE number=?1 AND step=?3 AND (state IN ('uncertain','dispatching') OR (generation=?2 AND state='sent')))", params![number,stored_time(playbook.generation).map_err(sql)?,id,stored_time(playbook.configuration_version).map_err(sql)?,revision,sender,target,state]).map_err(sql)?;
        }
        Ok(())
    }

    pub fn queue_handoffs(
        &mut self,
        number: u32,
        context: &DeliveryContext,
    ) -> Result<(), Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let issue = Self::read_issue(&tx, number)
            .map_err(sql)?
            .ok_or(IssueError::NotFound(number))?;
        if issue.state != context.state {
            return Err(delivery_error("Issue stage changed"));
        }
        let book = Self::read_playbook(&tx, number)?;
        Self::queue_ready(&tx, number, &book, context)?;
        tx.commit().map_err(sql)
    }

    /// Resolve only the original definitely-unsent intent, never a newer generation.
    pub fn reconcile_handoff(
        &mut self,
        handoff: &Handoff,
        context: &DeliveryContext,
    ) -> Result<(), Refusal> {
        if context.actor.id() != handoff.sender {
            return Err(delivery_error("Handoff origin changed"));
        }
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let unresolved: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM delivery_outbox WHERE id=?1 AND state='unresolved')",
                [handoff.id],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if unresolved {
            let issue = Self::read_issue(&tx, handoff.number)
                .map_err(sql)?
                .ok_or(IssueError::NotFound(handoff.number))?;
            let book = Self::read_playbook(&tx, handoff.number)?;
            let current = issue.state == context.state
                && book.generation == handoff.generation
                && book.configuration_version == handoff.configuration_version
                && book.source_revision.as_ref() == Some(&handoff.source_revision)
                && delivery::ready_steps(&book, &issue.state).contains(&handoff.step);
            if current {
                Self::queue_ready_step(&tx, handoff.number, &book, context, Some(&handoff.step))?;
            } else {
                tx.execute("UPDATE delivery_outbox SET state='superseded' WHERE id=?1 AND state='unresolved'", [handoff.id]).map_err(sql)?;
            }
        }
        tx.commit().map_err(sql)
    }

    pub fn unresolved_handoffs(&self) -> Result<Vec<Handoff>, Refusal> {
        self.read_handoffs(None, "unresolved")
    }

    pub fn pending_handoffs(&self) -> Result<Vec<Handoff>, Refusal> {
        self.read_handoffs(None, "pending")
    }

    pub fn handoffs(&self, number: u32) -> Result<Vec<Handoff>, Refusal> {
        self.read_handoffs(Some(number), "")
    }

    fn read_handoffs(&self, number: Option<u32>, state: &str) -> Result<Vec<Handoff>, Refusal> {
        let mut query = self.db.prepare("SELECT id,number,generation,step,configuration_version,source_revision,sender,target,state,message_id FROM delivery_outbox WHERE (?1 IS NULL AND state=?2) OR number=?1 ORDER BY id").map_err(sql)?;
        query
            .query_map(params![number, state], |r| {
                Ok(Handoff {
                    id: r.get(0)?,
                    number: r.get(1)?,
                    generation: time(r.get(2)?)?,
                    step: r.get(3)?,
                    configuration_version: time(r.get(4)?)?,
                    source_revision: r.get(5)?,
                    sender: r.get(6)?,
                    target: r.get(7)?,
                    state: r.get(8)?,
                    message_id: r.get(9)?,
                })
            })
            .map_err(sql)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sql)
    }

    pub fn mark_handoff(
        &self,
        id: i64,
        expected_state: &str,
        state: &str,
        message_id: Option<&str>,
    ) -> Result<bool, Refusal> {
        let from = match state {
            "dispatching" | "superseded" => "pending",
            "sent" | "uncertain" => "dispatching",
            _ => return Err(delivery_error("Invalid handoff transition")),
        };
        if from != expected_state {
            return Err(delivery_error("Invalid handoff source state"));
        }
        let changed = self
            .db
            .execute(
                "UPDATE delivery_outbox SET state=?2,message_id=?3 WHERE id=?1 AND state=?4",
                params![id, state, message_id, from],
            )
            .map_err(sql)?;
        Ok(changed == 1)
    }

    /// Derived exports never participate in a transaction's success or import state.
    pub fn export_playbook(&self, number: u32) -> Result<(), Refusal> {
        let playbook = self.playbook(number)?;
        let database = self
            .db
            .path()
            .ok_or_else(|| delivery_error("Database has no export directory"))?;
        let parent = Path::new(database)
            .parent()
            .ok_or_else(|| delivery_error("Database has no parent"))?;
        let issues = parent.join("issues");
        crate::platform::ensure_private_dir(&issues).map_err(delivery_error)?;
        let directory = issues.join(number.to_string());
        crate::platform::ensure_private_dir(&directory).map_err(delivery_error)?;
        crate::store::write_json(&directory.join("playbook.json"), &playbook)
            .map_err(delivery_error)?;
        let mut bytes = Vec::new();
        for event in &playbook.events {
            serde_json::to_writer(&mut bytes, event).map_err(delivery_error)?;
            bytes.push(b'\n');
        }
        crate::store::write_bytes(&directory.join("events.jsonl"), &bytes).map_err(delivery_error)
    }
}
