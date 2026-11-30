use super::*;
use crate::workflow::{StateId, default_workflow};

fn state() -> StateId {
    StateId::parse("in-progress").unwrap()
}
fn fixture() -> (Playbook, Context) {
    let mut workflow = default_workflow();
    workflow.delivery = vec![Step {
        id: "unit".into(),
        label: "Unit".into(),
        state: state(),
        roles: vec!["developer".into()],
        depends_on: vec![],
        required: true,
        independent_of_owner: false,
        assignee: AssigneeField::Owner,
    }];
    let context = Context {
        actor: Actor::Session {
            id: "codex:one".into(),
            name: "developer".into(),
            roles: vec!["developer".into()],
        },
        state: state(),
        owner_session: Some("codex:one".into()),
        assignees: BTreeMap::from([(AssigneeField::Owner, "codex:one".into())]),
        can_work: true,
    };
    let book = initialize(workflow, 7, 0);
    let book = apply(
        &book,
        &Operation {
            expected_version: book.version,
            action: Action::SetRevision {
                revision: "abc123".into(),
            },
        },
        &context,
        "Bind source",
        1,
    )
    .unwrap();
    (book, context)
}
fn run(book: &Playbook, context: &Context, action: Action) -> Result<Playbook, Error> {
    apply(
        book,
        &Operation {
            expected_version: book.version,
            action,
        },
        context,
        "Test operation",
        2,
    )
}
fn start(book: &Playbook) -> Action {
    Action::Start {
        step: "unit".into(),
        generation: book.generation,
        configuration_version: book.configuration_version,
        source_revision: book.source_revision.clone().unwrap(),
        target_session_id: "codex:one".into(),
    }
}

/* REQ-059: a same-role peer and a stale handoff cannot claim the assigned step. */
#[test]
fn claim_checks_exact_session_and_generation() {
    let (book, mut context) = fixture();
    context.actor = Actor::Session {
        id: "codex:other".into(),
        name: "other".into(),
        roles: vec!["developer".into()],
    };
    assert!(run(&book, &context, start(&book)).is_err());
    let (_, context) = fixture();
    let old_claim = start(&book);
    let next = run(
        &book,
        &context,
        Action::SetRevision {
            revision: "def456".into(),
        },
    )
    .unwrap();
    assert!(run(&next, &context, old_claim).is_err());
    assert!(run(&next, &context, start(&next)).is_ok());
}

/* REQ-059: retry invalidates an old generation even when source, config and target match. */
#[test]
fn retry_rejects_only_stale_generation_with_current_cas() {
    let (book, context) = fixture();
    let old_claim = start(&book);
    let blocked = run(
        &book,
        &context,
        Action::Block {
            step: "unit".into(),
            attempt_version: None,
            kind: BlockerKind::Environment,
            reason: "Dependency unavailable".into(),
        },
    )
    .unwrap();
    let retried = run(
        &blocked,
        &context,
        Action::Retry {
            step: "unit".into(),
            reason: "Dependency restored".into(),
        },
    )
    .unwrap();
    assert_eq!(retried.source_revision, book.source_revision);
    assert_eq!(retried.configuration_version, book.configuration_version);
    assert_ne!(retried.generation, book.generation);
    assert!(retried.version > book.version);
    let mut current_claim = old_claim.clone();
    let Action::Start { generation, .. } = &mut current_claim else {
        panic!("expected start claim");
    };
    *generation = retried.generation;
    assert_eq!(current_claim, start(&retried));
    // run supplies current aggregate CAS for both otherwise identical claims.
    assert!(run(&retried, &context, old_claim).is_err());
    assert!(run(&retried, &context, current_claim).is_ok());
}

/* REQ-059: current aggregate CAS never attaches a late result to a new attempt. */
#[test]
fn same_actor_late_result_cannot_complete_replacement_attempt() {
    let (book, context) = fixture();
    let first = run(&book, &context, start(&book)).unwrap();
    let attempt = first.version;
    let admin = Context {
        actor: Actor::Admin,
        ..context.clone()
    };
    let interrupted = run(
        &first,
        &admin,
        Action::Interrupt {
            step: "unit".into(),
            attempt_version: attempt,
            reason: "Interrupted".into(),
        },
    )
    .unwrap();
    let retried = run(
        &interrupted,
        &context,
        Action::Retry {
            step: "unit".into(),
            reason: "Retry".into(),
        },
    )
    .unwrap();
    let second = run(&retried, &context, start(&retried)).unwrap();
    let result = run(
        &second,
        &context,
        Action::Complete {
            step: "unit".into(),
            attempt_version: attempt,
            source_revision: "abc123".into(),
            result: Outcome::Pass,
            evidence: "Old result".into(),
        },
    );
    assert!(result.is_err());
    assert!(matches!(
        second.steps[0].execution,
        Execution::Running { .. }
    ));
}

/* REQ-059: source evidence reset preserves approval holds until an admin releases. */
#[test]
fn approval_hold_survives_revision_and_restart_round_trip() {
    let (book, context) = fixture();
    let held = run(
        &book,
        &context,
        Action::Block {
            step: "unit".into(),
            attempt_version: None,
            kind: BlockerKind::Approval,
            reason: "User choice".into(),
        },
    )
    .unwrap();
    let changed = run(
        &held,
        &context,
        Action::SetRevision {
            revision: "new-revision".into(),
        },
    )
    .unwrap();
    let changed: Playbook =
        serde_json::from_str(&serde_json::to_string(&changed).unwrap()).unwrap();
    assert!(changed.steps[0].approval_hold.is_some());
    assert!(run(&changed, &context, start(&changed)).is_err());
    assert!(
        run(
            &changed,
            &context,
            Action::ReleaseHold {
                step: "unit".into()
            }
        )
        .is_err()
    );
    let admin = Context {
        actor: Actor::Admin,
        ..context.clone()
    };
    let released = run(
        &changed,
        &admin,
        Action::ReleaseHold {
            step: "unit".into(),
        },
    )
    .unwrap();
    assert!(run(&released, &context, start(&released)).is_ok());
    assert_eq!(released.events.len(), changed.events.len() + 1);
}

/* REQ-059: required plans need a release marker and cannot skip their stage. */
#[test]
fn required_plan_rejects_missing_release_and_shortcut() {
    let (book, _) = fixture();
    assert!(validate(&book.configuration, &|_| true).is_empty());
    let mut missing = book.configuration.clone();
    for state in &mut missing.states {
        state.release = false;
    }
    assert!(!validate(&missing, &|_| true).is_empty());
    let mut shortcut = book.configuration.clone();
    shortcut.transitions.push(crate::workflow::Transition {
        from: crate::workflow::Source::State(StateId::parse("defined").unwrap()),
        to: StateId::parse("qa").unwrap(),
        guard: Default::default(),
    });
    assert!(!validate(&shortcut, &|_| true).is_empty());
    assert!(validate(&default_workflow(), &|_| true).is_empty());
}

/* REQ-059: cancelled issues do not need a passing plan; release entry always does. */
#[test]
fn cancellation_preserved_without_false_acceptance() {
    let (book, _) = fixture();
    assert!(check_move(&book, &state(), &StateId::parse("closed").unwrap()).is_ok());
    assert!(
        check_move(
            &book,
            &StateId::parse("qa").unwrap(),
            &StateId::parse("released").unwrap()
        )
        .is_err()
    );
    assert!(check_move(&book, &state(), &StateId::parse("review").unwrap()).is_err());
}

/* REQ-059: a failed branch does not block unrelated checks or fabricate acceptance. */
#[test]
fn independent_branch_progress_survives_failure() {
    let (mut book, context) = fixture();
    let mut independent = book.configuration.delivery[0].clone();
    independent.id = "lint".into();
    let mut dependent = independent.clone();
    dependent.id = "acceptance".into();
    dependent.depends_on = vec!["unit".into()];
    book.configuration.delivery.extend([independent, dependent]);
    book.steps
        .extend(["lint", "acceptance"].map(|id| StepState {
            id: id.into(),
            execution: Execution::Pending,
            approval_hold: None,
        }));
    let running = run(&book, &context, start(&book)).unwrap();
    let failed = run(
        &running,
        &context,
        Action::Complete {
            step: "unit".into(),
            attempt_version: running.version,
            source_revision: "abc123".into(),
            result: Outcome::NotPass,
            evidence: "Unit assertion failed".into(),
        },
    )
    .unwrap();
    assert_eq!(ready_steps(&failed, &state()), vec!["lint"]);
    assert!(check_move(&failed, &state(), &StateId::parse("review").unwrap()).is_err());
    let reset = run(
        &failed,
        &context,
        Action::SetRevision {
            revision: "new-source".into(),
        },
    )
    .unwrap();
    assert!(reset.events.iter().any(|event| matches!(&event.operation, Some(Action::Complete { evidence, .. }) if evidence == "Unit assertion failed")));
}

/* REQ-059: adoption cannot remove held steps, clear holds or reuse old evidence. */
#[test]
fn adoption_preserves_holds_and_history() {
    let (book, context) = fixture();
    let held = run(
        &book,
        &context,
        Action::Block {
            step: "unit".into(),
            attempt_version: None,
            kind: BlockerKind::Approval,
            reason: "Needs user".into(),
        },
    )
    .unwrap();
    assert!(
        adopt(
            &held,
            default_workflow(),
            8,
            held.version,
            &Actor::Admin,
            "Adopt",
            4
        )
        .is_err()
    );
    let adopted = adopt(
        &held,
        held.configuration.clone(),
        8,
        held.version,
        &Actor::Admin,
        "Adopt",
        4,
    )
    .unwrap();
    assert!(adopted.steps[0].approval_hold.is_some());
    assert_eq!(adopted.configuration_version, 8);
    assert_eq!(adopted.events.len(), held.events.len() + 1);
    assert_eq!(
        adopted.events.last().unwrap().configuration.as_ref(),
        Some(&adopted.configuration)
    );
    assert!(run(&adopted, &context, start(&adopted)).is_err());
}

/* REQ-059: malformed or unknown operation fields are rejected at deserialization. */
#[test]
fn operation_payload_refuses_unknown_fields() {
    let valid = r#"{"expected_version":1,"action":"set_revision","revision":"abc"}"#;
    assert!(serde_json::from_str::<Operation>(valid).is_ok());
    let extra = r#"{"expected_version":1,"action":"set_revision","revision":"abc","admin":true}"#;
    assert!(serde_json::from_str::<Operation>(extra).is_err());
}

/* REQ-059: a user recovery action must not impersonate the assigned native agent. */
#[test]
fn admin_cannot_claim_as_assigned_agent() {
    let (book, context) = fixture();
    let admin = Context {
        actor: Actor::Admin,
        ..context
    };
    assert!(run(&book, &admin, start(&book)).is_err());
    assert!(matches!(book.steps[0].execution, Execution::Pending));
}

/* REQ-059: reassignment does not transfer ownership of an existing running attempt. */
#[test]
fn reassignment_does_not_transfer_attempt_ownership() {
    let (book, context) = fixture();
    let running = run(&book, &context, start(&book)).unwrap();
    let mut reassigned = context.clone();
    reassigned
        .assignees
        .insert(AssigneeField::Owner, "codex:two".into());
    reassigned.owner_session = Some("codex:two".into());
    reassigned.actor = Actor::Session {
        id: "codex:two".into(),
        name: "replacement".into(),
        roles: vec!["developer".into()],
    };
    let result = Action::Complete {
        step: "unit".into(),
        attempt_version: running.version,
        source_revision: "abc123".into(),
        result: Outcome::Pass,
        evidence: "Bound result".into(),
    };
    assert!(run(&running, &reassigned, result.clone()).is_err());
    reassigned.actor = context.actor;
    assert!(run(&running, &reassigned, result).is_ok());
}

/* REQ-059: returning to a required stage invalidates its results without erasing history. */
#[test]
fn stage_reentry_resets_acceptance_but_preserves_attempt_evidence() {
    let (book, context) = fixture();
    let running = run(&book, &context, start(&book)).unwrap();
    let passed = run(
        &running,
        &context,
        Action::Complete {
            step: "unit".into(),
            attempt_version: running.version,
            source_revision: "abc123".into(),
            result: Outcome::Pass,
            evidence: "First visit passed".into(),
        },
    )
    .unwrap();
    assert!(check_move(&passed, &state(), &StateId::parse("review").unwrap()).is_ok());
    let reentered = enter_stage(&passed, &state(), context.actor.id(), "Returned for fix", 9);
    assert!(check_move(&reentered, &state(), &StateId::parse("review").unwrap()).is_err());
    assert!(reentered.events.iter().any(|event| matches!(&event.operation, Some(Action::Complete { evidence, .. }) if evidence == "First visit passed")));
    assert!(run(&reentered, &context, start(&passed)).is_err());
}

/* REQ-059: cyclic dependencies are rejected even when the containing FSM permits cycles. */
#[test]
fn dependency_cycles_are_rejected() {
    let (book, _) = fixture();
    let mut config = book.configuration;
    let mut second = config.delivery[0].clone();
    second.id = "second".into();
    second.depends_on = vec!["unit".into()];
    config.delivery[0].depends_on = vec!["second".into()];
    config.delivery.push(second);
    assert!(
        validate(&config, &|_| true)
            .iter()
            .any(|message| message.contains("cycle"))
    );
}

/* REQ-059: an empty plan leaves transition validation and messages to the existing FSM. */
#[test]
fn empty_plan_does_not_preempt_workflow_transition_errors() {
    let book = initialize(default_workflow(), 0, 0);
    let from = StateId::parse("defined").unwrap();
    let to = StateId::parse("review").unwrap();
    assert!(book.configuration.guard(&from, &to).is_none());
    assert!(check_move(&book, &from, &to).is_ok());
}
