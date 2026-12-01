use super::*;
use crate::workflow::{NoteLabel, Verdict};

pub fn apply(
    book: &Playbook,
    operation: &Operation,
    context: &Context,
    note: &str,
    at: i64,
) -> Result<Playbook, Error> {
    check_version(book, operation.expected_version, note)?;
    let mut next = book.clone();
    match &operation.action {
        Action::SetRevision { revision } => {
            if !context.actor.is_admin()
                && context
                    .assignees
                    .get(&crate::workflow::AssigneeField::Assigned)
                    .map(String::as_str)
                    != Some(context.actor.id())
            {
                return Err(refused(
                    "Only the assigned agent or user can bind a source revision",
                ));
            }
            if !text_valid(revision, 200)
                || revision.chars().any(char::is_control)
                || book.source_revision.as_ref() == Some(revision)
            {
                return Err(invalid(
                    "Use a new, nonempty source revision of at most 200 characters",
                ));
            }
            no_running(book)?;
            next.source_revision = Some(revision.clone());
            next.generation += 1;
            for step in &mut next.steps {
                step.execution = Execution::Pending;
            }
        }
        Action::Start {
            step,
            generation,
            configuration_version,
            source_revision,
            target_session_id,
        } => {
            let (definition, index) = find_step(book, step)?;
            authorize(definition, context)?;
            if context.actor.id() != target_session_id
                || *generation != book.generation
                || *configuration_version != book.configuration_version
                || book.source_revision.as_ref() != Some(source_revision)
                || assigned_target(definition, context) != Some(target_session_id.as_str())
            {
                return Err(refused(
                    "Stale or mismatched handoff; read the current assigned step",
                ));
            }
            if !is_ready(book, definition) {
                return Err(refused("Step is not ready or has an approval hold"));
            }
            next.steps[index].execution = Execution::Running {
                attempt_version: book.version + 1,
                actor: context.actor.id().to_owned(),
                source_revision: source_revision.clone(),
            };
        }
        Action::Complete {
            step,
            attempt_version,
            source_revision,
            result,
            evidence,
        } => {
            let (definition, index) = find_step(book, step)?;
            if definition.state != context.state {
                return Err(refused("Attempt belongs to a previous stage"));
            }
            running(book, index, *attempt_version, context)?;
            if book.source_revision.as_ref() != Some(source_revision) {
                return Err(refused("Result belongs to another source revision"));
            }
            if !text_valid(evidence, 4000) {
                return Err(invalid("Evidence must contain 1 to 4000 characters"));
            }
            next.steps[index].execution = match result {
                Outcome::Pass => Execution::Passed {
                    evidence: evidence.clone(),
                },
                Outcome::NotPass => Execution::Failed {
                    evidence: evidence.clone(),
                },
            };
        }
        Action::Block {
            step,
            attempt_version,
            kind,
            reason,
        } => {
            let (definition, index) = find_step(book, step)?;
            bound_revision(book)?;
            if !text_valid(reason, 4000) {
                return Err(invalid("A blocker needs a reason of 1 to 4000 characters"));
            }
            if let Some(attempt) = attempt_version {
                running(book, index, *attempt, context)?;
            } else {
                authorize(definition, context)?;
                if !is_ready(book, definition) {
                    return Err(refused(
                        "Only a ready step can be blocked without its running attempt token",
                    ));
                }
            }
            next.steps[index].execution = Execution::Blocked {
                kind: *kind,
                reason: reason.clone(),
            };
            if *kind == BlockerKind::Approval {
                next.steps[index].approval_hold = Some(reason.clone());
            }
        }
        Action::Retry { step, reason } => {
            let (definition, index) = find_step(book, step)?;
            authorize(definition, context)?;
            bound_revision(book)?;
            if !text_valid(reason, 4000) {
                return Err(invalid("A retry needs a reason of 1 to 4000 characters"));
            }
            let current = &book.steps[index];
            if current.approval_hold.is_some()
                || !matches!(
                    current.execution,
                    Execution::Failed { .. } | Execution::Blocked { .. }
                )
            {
                return Err(refused(
                    "Retry requires a failed or blocked step without an approval hold",
                ));
            }
            next.steps[index].execution = Execution::Pending;
            next.generation += 1;
        }
        Action::ReleaseHold { step } => {
            admin(context)?;
            let (_, index) = find_step(book, step)?;
            if book.steps[index].approval_hold.is_none() {
                return Err(refused("This step has no approval hold"));
            }
            next.steps[index].approval_hold = None;
            next.steps[index].execution = Execution::Pending;
            next.generation += 1;
        }
        Action::Interrupt {
            step,
            attempt_version,
            reason,
        } => {
            admin(context)?;
            let (_, index) = find_step(book, step)?;
            running(book, index, *attempt_version, context)?;
            if !text_valid(reason, 4000) {
                return Err(invalid(
                    "An interruption needs a reason of 1 to 4000 characters",
                ));
            }
            next.steps[index].execution = Execution::Blocked {
                kind: BlockerKind::Scheduling,
                reason: reason.clone(),
            };
        }
        Action::Skip { step, reason } => {
            admin(context)?;
            let (definition, index) = find_step(book, step)?;
            if definition.required
                || book.steps[index].approval_hold.is_some()
                || matches!(book.steps[index].execution, Execution::Running { .. })
            {
                return Err(refused(
                    "Only an optional, unheld, non-running step can be skipped",
                ));
            }
            if !text_valid(reason, 4000) {
                return Err(invalid("Skipping needs a reason of 1 to 4000 characters"));
            }
            next.steps[index].execution = Execution::Skipped {
                reason: reason.clone(),
            };
        }
        Action::Adopt { .. } => {
            return Err(invalid(
                "Adoption requires the selected project configuration",
            ));
        }
    }
    let action = match &operation.action {
        Action::SetRevision { .. } => "set_revision",
        Action::Start { .. } => "start",
        Action::Complete { .. } => "complete",
        Action::Block { .. } => "block",
        Action::Retry { .. } => "retry",
        Action::ReleaseHold { .. } => "release_hold",
        Action::Interrupt { .. } => "interrupt",
        Action::Skip { .. } => "skip",
        Action::Adopt { .. } => "adopt",
    };
    record(&mut next, context.actor.id(), action, note, at);
    if let Some(event) = next.events.last_mut() {
        event.operation = Some(operation.action.clone());
    }
    Ok(next)
}

pub fn adopt(
    book: &Playbook,
    configuration: Workflow,
    configuration_version: u64,
    expected_version: u64,
    actor: &Actor,
    note: &str,
    at: i64,
) -> Result<Playbook, Error> {
    check_version(book, expected_version, note)?;
    if !actor.is_admin() {
        return Err(refused("Only the user can adopt a configuration"));
    }
    no_running(book)?;
    if book
        .steps
        .iter()
        .any(|s| s.approval_hold.is_some() && !configuration.delivery.iter().any(|d| d.id == s.id))
    {
        return Err(refused(
            "Release approval holds explicitly before removing their steps",
        ));
    }
    let mut next = book.clone();
    next.steps = configuration
        .delivery
        .iter()
        .map(|s| StepState {
            id: s.id.clone(),
            execution: Execution::Pending,
            approval_hold: book
                .steps
                .iter()
                .find(|old| old.id == s.id)
                .and_then(|old| old.approval_hold.clone()),
        })
        .collect();
    next.configuration = configuration;
    next.configuration_version = configuration_version;
    next.generation += 1;
    record(&mut next, actor.id(), "adopt", note, at);
    if let Some(event) = next.events.last_mut() {
        event.operation = Some(Action::Adopt {
            configuration_version,
        });
        event.configuration = Some(next.configuration.clone());
    }
    Ok(next)
}

/// Checks only delivery evidence; the workflow/issue owners still apply their guards.
pub fn check_move(book: &Playbook, from: &StateId, to: &StateId) -> Result<(), Error> {
    let workflow = &book.configuration;
    if workflow.delivery.is_empty() {
        return Ok(());
    }
    let guard = workflow
        .guard(from, to)
        .ok_or_else(|| refused("The pinned workflow has no such transition"))?;
    let release = workflow.release_state() == Some(to);
    let rejection = guard.result == Some(Verdict::NotPass);
    let cancellation = !release && workflow.is_final(to) && guard.note_label == NoteLabel::Reason;
    if !release && (rejection || cancellation) {
        return Ok(());
    }
    let missing: Vec<&str> = workflow
        .delivery
        .iter()
        .filter(|s| s.required && (release || &s.state == from))
        .filter(|s| {
            !book.steps.iter().any(|result| {
                result.id == s.id
                    && result.approval_hold.is_none()
                    && matches!(result.execution, Execution::Passed { .. })
            })
        })
        .map(|s| s.id.as_str())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(refused(&format!(
            "Required delivery checks have not passed: {}",
            missing.join(", ")
        )))
    }
}

/// Invalidate claims on an actual assignment change without discarding evidence.
/// The store owns the assignment edit and commits this aggregate with it.
pub fn assignment_changed(
    book: &Playbook,
    actor: &str,
    note: &str,
    at: i64,
) -> Result<Playbook, Error> {
    check_version(book, book.version, note)?;
    no_running(book)?;
    let mut next = book.clone();
    next.generation += 1;
    record(&mut next, actor, "assignment_changed", note, at);
    Ok(next)
}

pub fn enter_stage(book: &Playbook, to: &StateId, actor: &str, note: &str, at: i64) -> Playbook {
    let mut next = book.clone();
    for execution in &mut next.steps {
        if book
            .configuration
            .delivery
            .iter()
            .any(|s| s.id == execution.id && &s.state == to)
        {
            execution.execution = Execution::Pending;
        }
    }
    next.generation += 1;
    record(&mut next, actor, "enter_stage", note, at);
    next
}
fn find_step<'a>(book: &'a Playbook, id: &str) -> Result<(&'a Step, usize), Error> {
    let definition = book
        .configuration
        .delivery
        .iter()
        .find(|s| s.id == id)
        .ok_or_else(|| invalid("Unknown delivery step"))?;
    let index = book
        .steps
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(|| invalid("Playbook is missing its step state"))?;
    Ok((definition, index))
}
fn authorize(step: &Step, context: &Context) -> Result<(), Error> {
    if step.state != context.state || !context.can_work {
        return Err(refused(
            "Step is outside the current stage or issue work-in-progress rules",
        ));
    }
    let target = assigned_target(step, context)
        .ok_or_else(|| refused("Assigned agent is missing or ambiguous"))?;
    if !context.actor.is_admin() {
        let Actor::Session { id, roles, .. } = &context.actor else {
            return Err(refused("A live agent is required"));
        };
        if id != target {
            return Err(refused("Only the exact assigned agent can claim this step"));
        }
        if !step.roles.is_empty() && !step.roles.iter().any(|r| roles.contains(r)) {
            return Err(refused("Assigned agent does not hold a required role"));
        }
        if step.independent_of_owner && context.owner_session.as_deref() == Some(id) {
            return Err(refused("This step requires an agent other than the owner"));
        }
    }
    Ok(())
}
fn running(book: &Playbook, index: usize, attempt: u64, context: &Context) -> Result<(), Error> {
    let step = &book.steps[index];
    if step.approval_hold.is_some() {
        return Err(refused("Only the user can release this approval hold"));
    }
    match &step.execution {
        Execution::Running {
            attempt_version,
            actor,
            source_revision,
        } if *attempt_version == attempt
            && (context.actor.is_admin() || context.actor.id() == actor)
            && book.source_revision.as_ref() == Some(source_revision) =>
        {
            Ok(())
        }
        _ => Err(refused(
            "Running attempt, actor or source revision does not match",
        )),
    }
}
fn check_version(book: &Playbook, expected: u64, note: &str) -> Result<(), Error> {
    if book.version != expected {
        return Err(Error::Conflict);
    }
    if !text_valid(note, 4000) {
        return Err(invalid("A note of 1 to 4000 characters is required"));
    }
    Ok(())
}
fn bound_revision(book: &Playbook) -> Result<(), Error> {
    if book.source_revision.is_none() {
        Err(refused("Bind the source revision before execution"))
    } else {
        Ok(())
    }
}
fn no_running(book: &Playbook) -> Result<(), Error> {
    if book
        .steps
        .iter()
        .any(|s| matches!(s.execution, Execution::Running { .. }))
    {
        Err(refused(
            "Interrupt running attempts explicitly before resetting evidence",
        ))
    } else {
        Ok(())
    }
}
fn admin(context: &Context) -> Result<(), Error> {
    if context.actor.is_admin() {
        Ok(())
    } else {
        Err(refused("This operation requires the authenticated user"))
    }
}
fn refused(message: &str) -> Error {
    Error::Refused(message.to_owned())
}
fn invalid(message: &str) -> Error {
    Error::Invalid(message.to_owned())
}
