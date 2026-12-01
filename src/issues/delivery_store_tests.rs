use super::*;
use crate::delivery::{self, Action, Actor, Context as DeliveryContext, Operation};

struct FixtureFolder {
    _container: tempfile::TempDir,
    project: std::path::PathBuf,
}
impl FixtureFolder {
    fn path(&self) -> &Path {
        &self.project
    }
}

/* REQ-059: create the private project folder through the production permission owner. */
fn folder() -> FixtureFolder {
    let container = tempfile::tempdir().unwrap();
    let project = container.path().join("project");
    crate::platform::ensure_private_dir(&project).unwrap();
    FixtureFolder {
        _container: container,
        project,
    }
}
fn create(store: &mut IssueStore) -> Issue {
    store
        .create(
            NewIssue {
                title: "Delivery".into(),
                criteria: vec!["Verified".into()],
                ..NewIssue::default()
            },
            Who::User,
            1,
            &|_| true,
        )
        .unwrap()
}
fn context(issue: &Issue) -> DeliveryContext {
    DeliveryContext {
        actor: Actor::Admin,
        state: issue.state.clone(),
        owner_session: None,
        assignees: BTreeMap::new(),
        can_work: true,
    }
}

/* REQ-059: persisted playbook and issue history change atomically; stale requests write nothing. */
#[test]
fn playbook_update_is_atomic_and_stale_requests_preserve_history() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = create(&mut store);
    let before = store.playbook(issue.number).unwrap();
    let operation = Operation {
        expected_version: before.version,
        action: Action::SetRevision {
            revision: "commit-a".into(),
        },
    };
    store.fail_before_commit = true;
    assert!(
        store
            .update_playbook(issue.number, &operation, &context(&issue), "Bind source", 2)
            .is_err()
    );
    assert_eq!(store.playbook(issue.number).unwrap(), before);
    assert_eq!(store.get(issue.number).unwrap().version(), issue.version());
    store.fail_before_commit = false;
    let next = store
        .update_playbook(issue.number, &operation, &context(&issue), "Bind source", 2)
        .unwrap();
    assert_eq!(next.version(), issue.version() + 1);
    assert!(
        store
            .update_playbook(issue.number, &operation, &context(&issue), "Stale bind", 3)
            .is_err()
    );
    drop(store);
    let store = IssueStore::open(dir.path()).unwrap();
    assert_eq!(
        store
            .playbook(issue.number)
            .unwrap()
            .source_revision
            .as_deref(),
        Some("commit-a")
    );
    assert_eq!(store.get(issue.number).unwrap().version(), next.version());
}

/* REQ-059: exports are derived and append-only events cannot be rewritten. */
#[test]
fn exports_regenerate_from_database_and_events_are_append_only() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = create(&mut store);
    store.export_playbook(issue.number).unwrap();
    let path = dir
        .path()
        .join("issues")
        .join(issue.number.to_string())
        .join("playbook.json");
    std::fs::write(&path, "corrupt").unwrap();
    store.export_playbook(issue.number).unwrap();
    let exported: delivery::Playbook =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(exported, store.playbook(issue.number).unwrap());
    assert!(
        store
            .db
            .execute(
                "DELETE FROM delivery_events WHERE number = ?1",
                [issue.number]
            )
            .is_err()
    );
}

/* REQ-060: explicit fixture rules isolate routing from default phase-role policy. */
fn configured(store: &mut IssueStore) -> Issue {
    store
        .create(
            NewIssue {
                title: "Planning release".into(),
                kind: Kind::Release,
                version: Some(Version::parse("1.0").unwrap()),
                ..NewIssue::default()
            },
            Who::User,
            0,
            &|_| true,
        )
        .unwrap();
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
        // REQ-060: outbox fixtures explicitly use a non-WIP queue.
        if state.start {
            state.wip = false;
        }
    }
    workflow.delivery.push(delivery::Step {
        id: "inspect".into(),
        label: "Inspect".into(),
        state: StateId::parse("defined").unwrap(),
        roles: Vec::new(),
        depends_on: Vec::new(),
        required: false,
        independent_of_owner: false,
        assignee: crate::workflow::AssigneeField::Assigned,
    });
    store
        .save_workflow(0, workflow, &BTreeMap::new(), 1, &|_| true)
        .unwrap();
    store
        .create(
            NewIssue {
                title: "Targeted delivery".into(),
                criteria: vec!["One exact recipient".into()],
                assigned: Some("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
                release: Some(Version::parse("1.0").unwrap()),
                ..NewIssue::default()
            },
            Who::User,
            2,
            &|_| true,
        )
        .unwrap()
}
fn sender(issue: &Issue) -> DeliveryContext {
    DeliveryContext {
        actor: Actor::Admin,
        state: issue.state.clone(),
        owner_session: Some("codex:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into()),
        assignees: [(
            crate::workflow::AssigneeField::Assigned,
            "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
        )]
        .into(),
        can_work: true,
    }
}

/* REQ-059: pending handoffs survive restart; uncertain dispatch never retries or redirects. */
#[test]
fn outbox_is_atomic_single_target_and_recovers_uncertain_without_resend() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = configured(&mut store);
    let context = sender(&issue);
    let operation = Operation {
        expected_version: 0,
        action: Action::SetRevision {
            revision: "source-a".into(),
        },
    };
    store.fail_before_commit = true;
    assert!(
        store
            .update_playbook(issue.number, &operation, &context, "Bind source", 3)
            .is_err()
    );
    assert!(store.pending_handoffs().unwrap().is_empty());
    store.fail_before_commit = false;
    store
        .update_playbook(issue.number, &operation, &context, "Bind source", 3)
        .unwrap();
    store.queue_handoffs(issue.number, &context).unwrap();
    let pending = store.pending_handoffs().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].target,
        "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    );
    assert!(
        store
            .mark_handoff(pending[0].id, "pending", "dispatching", None)
            .unwrap()
    );
    assert!(
        !store
            .mark_handoff(pending[0].id, "pending", "dispatching", None)
            .unwrap()
    );
    drop(store);
    let mut store = IssueStore::open(dir.path()).unwrap();
    assert!(store.pending_handoffs().unwrap().is_empty());
    assert_eq!(store.handoffs(issue.number).unwrap()[0].state, "uncertain");
    let mut reassigned = context;
    reassigned.assignees.insert(
        crate::workflow::AssigneeField::Assigned,
        "codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc".into(),
    );
    store.queue_handoffs(issue.number, &reassigned).unwrap();
    assert!(store.pending_handoffs().unwrap().is_empty());
    assert_eq!(store.handoffs(issue.number).unwrap().len(), 1);
    let before = store.playbook(issue.number).unwrap();
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: before.version,
                action: Action::SetRevision {
                    revision: "source-b".into(),
                },
            },
            &reassigned,
            "New source must not resend uncertain delivery",
            5,
        )
        .unwrap();
    assert!(store.playbook(issue.number).unwrap().generation > before.generation);
    assert!(store.pending_handoffs().unwrap().is_empty());
    assert_eq!(store.handoffs(issue.number).unwrap().len(), 1);
    assert_eq!(store.handoffs(issue.number).unwrap()[0].state, "uncertain");
}

/* REQ-059: config saves preserve configured issue snapshots and unresolved routing is visible. */
#[test]
fn configured_snapshot_survives_save_and_missing_target_is_not_broadcast() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = configured(&mut store);
    let pinned = store.playbook(issue.number).unwrap();
    store
        .save_workflow(1, default_workflow(), &BTreeMap::new(), 3, &|_| true)
        .unwrap();
    assert_eq!(store.playbook(issue.number).unwrap(), pinned);
    let mut context = sender(&issue);
    context.assignees.clear();
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: 0,
                action: Action::SetRevision {
                    revision: "source-a".into(),
                },
            },
            &context,
            "Bind source",
            4,
        )
        .unwrap();
    assert!(store.pending_handoffs().unwrap().is_empty());
    let handoffs = store.handoffs(issue.number).unwrap();
    assert_eq!(handoffs.len(), 1);
    assert_eq!(handoffs[0].state, "unresolved");
    assert_eq!(handoffs[0].target, "");
}

/* REQ-059: active work in an older pinned snapshot still occupies the owner's WIP slot. */
#[test]
fn mixed_snapshot_wip_cannot_hide_an_older_active_issue() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let first = configured(&mut store);
    let moving = |to: &str| Move {
        to: StateId::parse(to).unwrap(),
        note: "Start work".into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    };
    store
        .move_issue(first.number, moving("in-progress"), Mover::User, 3, None)
        .unwrap();
    let mut current = default_workflow();
    for state in &mut current.states {
        state.rules.clear();
        // REQ-060: preserve the queue while changing only the active snapshot.
        if state.start {
            state.wip = false;
        }
    }
    let changed = current
        .states
        .iter_mut()
        .find(|s| s.id.as_str() == "in-progress")
        .unwrap();
    changed.wip = false;
    changed.open = false;
    current.transitions.push(crate::workflow::Transition {
        from: crate::workflow::Source::State(StateId::parse("defined").unwrap()),
        to: StateId::parse("fix").unwrap(),
        guard: crate::workflow::Guard::default(),
    });
    store
        .save_workflow(1, current, &BTreeMap::new(), 4, &|_| true)
        .unwrap();
    let second = store
        .create(
            NewIssue {
                title: "Second work".into(),
                criteria: vec!["Done".into()],
                assigned: Some("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
                release: Some(Version::parse("1.0").unwrap()),
                ..NewIssue::default()
            },
            Who::User,
            5,
            &|_| true,
        )
        .unwrap();
    let before = store.get(second.number).unwrap();
    assert!(
        matches!(store.move_issue(second.number, moving("fix"), Mover::User, 6, None), Err(Refusal::Issue(IssueError::Wip { number, .. })) if number == first.number)
    );
    assert_eq!(store.get(second.number).unwrap(), before);
    let issues = store.all().unwrap();
    let snapshots = store.workflow_snapshots().unwrap();
    let workflow_for = |i: &Issue| &snapshots[&i.number];
    let listed = board::list_with(&issues, &board::Filter::default(), &workflow_for);
    assert!(listed.iter().any(|(i, _)| i.number == first.number));
    let work = working::working_on_with(
        &issues,
        "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        None,
        &workflow_for,
    )
    .unwrap();
    assert_eq!(work.number, first.number);
    assert_eq!(work.wip, 1);
    assert_eq!(
        store
            .search("Targeted", &board::Filter::default(), 20)
            .unwrap()[0]
            .issue
            .number,
        first.number
    );
}

/* REQ-059: reassignment and its new target intent commit together, including rollback. */
#[test]
fn assignment_edit_and_target_handoff_are_one_transaction() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = configured(&mut store);
    let context = sender(&issue);
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: 0,
                action: Action::SetRevision {
                    revision: "source-a".into(),
                },
            },
            &context,
            "Bind source",
            3,
        )
        .unwrap();
    let edit = fields::Edit {
        assigned: Some(Some("codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc".into())),
        note: "Assign successor".into(),
        ..fields::Edit::default()
    };
    let roster = Roster::new([
        ("codex:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into(), None),
        ("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(), None),
        ("codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc".into(), None),
    ]);
    let resolve = |next: &Issue| {
        let mut context = sender(next);
        context.assignees.insert(
            crate::workflow::AssigneeField::Assigned,
            next.assigned.as_deref().unwrap().to_owned(),
        );
        context
    };
    store.fail_before_commit = true;
    assert!(
        store
            .edit_in_with_delivery(issue.number, edit.clone(), Who::User, 4, &roster, &resolve)
            .is_err()
    );
    assert_eq!(
        store.get(issue.number).unwrap().assigned.as_deref(),
        Some("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
    );
    assert_eq!(
        store.pending_handoffs().unwrap()[0].target,
        "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    );
    store.fail_before_commit = false;
    let before_generation = store.playbook(issue.number).unwrap().generation;
    store
        .edit_in_with_delivery(issue.number, edit, Who::User, 4, &roster, &resolve)
        .unwrap();
    assert_eq!(
        store.playbook(issue.number).unwrap().generation,
        before_generation + 1
    );
    let pending = store.pending_handoffs().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].generation, before_generation + 1);
    assert_eq!(
        pending[0].target,
        "codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc"
    );
    assert_eq!(store.handoffs(issue.number).unwrap()[0].state, "superseded");
}

/* REQ-059: stale unresolved intents cannot claim a newer revision; resolving the
current intent repeatedly creates one target notice without changing execution. */
#[test]
fn unresolved_reconciliation_preserves_generation_and_deduplicates() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = configured(&mut store);
    let resolved = sender(&issue);
    let mut missing = resolved.clone();
    missing.assignees.clear();
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: 0,
                action: Action::SetRevision {
                    revision: "source-a".into(),
                },
            },
            &missing,
            "Wait for recipient",
            3,
        )
        .unwrap();
    let stale = store.unresolved_handoffs().unwrap().remove(0);
    let book = store.playbook(issue.number).unwrap();
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: book.version,
                action: Action::SetRevision {
                    revision: "source-b".into(),
                },
            },
            &missing,
            "Different source still waits",
            4,
        )
        .unwrap();
    let before = store.playbook(issue.number).unwrap();
    let version = store.get(issue.number).unwrap().version();

    store.reconcile_handoff(&stale, &resolved).unwrap();
    assert!(store.pending_handoffs().unwrap().is_empty());
    assert_eq!(store.handoffs(issue.number).unwrap()[0].state, "superseded");
    let current = store.unresolved_handoffs().unwrap();
    assert_eq!(current.len(), 1);
    assert_eq!(current[0].generation, before.generation);
    assert_eq!(current[0].source_revision, "source-b");
    store.reconcile_handoff(&current[0], &resolved).unwrap();
    store.reconcile_handoff(&current[0], &resolved).unwrap();
    let pending = store.pending_handoffs().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(
        pending[0].target,
        "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
    );
    assert_eq!(pending[0].generation, before.generation);
    assert_eq!(pending[0].source_revision, "source-b");
    assert!(store.unresolved_handoffs().unwrap().is_empty());
    assert_eq!(store.playbook(issue.number).unwrap(), before);
    assert_eq!(store.get(issue.number).unwrap().version(), version);
}

/* REQ-059: reconciliation does not bypass cross-generation uncertainty, even
when an older pending send crosses its dispatch boundary after a newer intent exists. */
#[test]
fn unresolved_reconciliation_never_resends_dispatching_or_uncertain_steps() {
    for delivery_state in ["dispatching", "uncertain"] {
        let dir = folder();
        let mut store = IssueStore::open(dir.path()).unwrap();
        let issue = configured(&mut store);
        let resolved = sender(&issue);
        store
            .update_playbook(
                issue.number,
                &Operation {
                    expected_version: 0,
                    action: Action::SetRevision {
                        revision: "source-a".into(),
                    },
                },
                &resolved,
                "Old pending generation",
                3,
            )
            .unwrap();
        let older = store.pending_handoffs().unwrap().remove(0);
        let mut missing = resolved.clone();
        missing.assignees.clear();
        let book = store.playbook(issue.number).unwrap();
        store
            .update_playbook(
                issue.number,
                &Operation {
                    expected_version: book.version,
                    action: Action::SetRevision {
                        revision: "source-b".into(),
                    },
                },
                &missing,
                "New unresolved generation",
                4,
            )
            .unwrap();
        let current = store.unresolved_handoffs().unwrap().remove(0);
        assert!(current.generation > older.generation);
        assert!(
            store
                .mark_handoff(older.id, "pending", "dispatching", None)
                .unwrap()
        );
        if delivery_state == "uncertain" {
            assert!(
                store
                    .mark_handoff(older.id, "dispatching", "uncertain", None)
                    .unwrap()
            );
        }
        let before = store.playbook(issue.number).unwrap();

        store.reconcile_handoff(&current, &resolved).unwrap();
        store.reconcile_handoff(&current, &resolved).unwrap();
        assert!(
            store.pending_handoffs().unwrap().is_empty(),
            "{delivery_state}"
        );
        let handoffs = store.handoffs(issue.number).unwrap();
        assert_eq!(handoffs.len(), 2);
        assert_eq!(
            handoffs.iter().find(|h| h.id == older.id).unwrap().state,
            delivery_state
        );
        assert_eq!(
            handoffs.iter().find(|h| h.id == current.id).unwrap().state,
            "superseded"
        );
        assert_eq!(store.playbook(issue.number).unwrap(), before);
    }
}

fn claim(store: &IssueStore, issue: &Issue, role: &str) -> (Operation, DeliveryContext) {
    let book = store.playbook(issue.number).unwrap();
    let target = issue.assigned.clone().unwrap();
    let operation = Operation {
        expected_version: book.version,
        action: Action::Start {
            step: "inspect".into(),
            generation: book.generation,
            configuration_version: book.configuration_version,
            source_revision: book.source_revision.clone().unwrap(),
            target_session_id: target.clone(),
        },
    };
    let mut context = sender(issue);
    context.actor = Actor::Session {
        id: target,
        name: "Assigned peer".into(),
        roles: vec![role.into()],
    };
    (operation, context)
}
fn bind_source(store: &mut IssueStore, issue: &Issue) {
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: store.playbook(issue.number).unwrap().version,
                action: Action::SetRevision {
                    revision: "checked-source".into(),
                },
            },
            &sender(issue),
            "Bind fixture source",
            10,
        )
        .unwrap();
}

/* REQ-060: a claim checks dependency readiness in its transaction, not a stale adapter flag. */
#[test]
fn start_refuses_open_dependency_and_blocker_without_mutation() {
    for textual_blocker in [false, true] {
        let dir = folder();
        let mut store = IssueStore::open(dir.path()).unwrap();
        let issue = configured(&mut store);
        let dependency = create(&mut store);
        let issue = store
            .edit(
                issue.number,
                fields::Edit {
                    blocker: textual_blocker.then(|| "Waiting for input".into()),
                    waits_for: (!textual_blocker).then_some(Some(dependency.number)),
                    note: "Wait before execution".into(),
                    ..fields::Edit::default()
                },
                Who::User,
                4,
                &|_| true,
            )
            .unwrap();
        bind_source(&mut store, &issue);
        let (operation, context) = claim(&store, &issue, "developer");
        let before = store.playbook(issue.number).unwrap();
        let previous = store.get(issue.number).unwrap();
        let error = store
            .update_playbook(issue.number, &operation, &context, "Claim blocked work", 11)
            .unwrap_err();
        assert!(error.to_string().contains("blocked"), "{error}");
        assert_eq!(store.playbook(issue.number).unwrap(), before);
        assert_eq!(store.get(issue.number).unwrap(), previous);
    }
}

/* REQ-060: an empty step-role list cannot bypass the pinned phase's role requirement. */
#[test]
fn start_refuses_changed_phase_role_and_accepts_current_role() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = configured(&mut store);
    let mut configuration = store.playbook(issue.number).unwrap().configuration;
    configuration
        .states
        .iter_mut()
        .find(|state| state.id == issue.state)
        .unwrap()
        .rules = vec![crate::workflow::AssignRule {
        field: crate::workflow::AssigneeField::Assigned,
        roles: vec!["developer".into()],
    }];
    store
        .save_workflow(1, configuration, &BTreeMap::new(), 4, &|_| true)
        .unwrap();
    store
        .update_playbook(
            issue.number,
            &Operation {
                expected_version: 0,
                action: Action::Adopt {
                    configuration_version: 2,
                },
            },
            &sender(&issue),
            "Adopt phase rule",
            5,
        )
        .unwrap();
    bind_source(&mut store, &issue);
    let (operation, context) = claim(&store, &issue, "reviewer");
    let before = store.playbook(issue.number).unwrap();
    let error = store
        .update_playbook(
            issue.number,
            &operation,
            &context,
            "Role changed after assignment",
            11,
        )
        .unwrap_err();
    assert!(error.to_string().contains("phase role"), "{error}");
    assert_eq!(store.playbook(issue.number).unwrap(), before);
    let (operation, context) = claim(&store, &issue, "developer");
    store
        .update_playbook(
            issue.number,
            &operation,
            &context,
            "Correct current phase role",
            12,
        )
        .unwrap();
    assert!(matches!(
        store.playbook(issue.number).unwrap().steps[0].execution,
        delivery::Execution::Running { .. }
    ));
}

/* REQ-060: reassignment cannot terminate a live attempt or erase its evidence. */
#[test]
fn assignment_change_refuses_running_attempt_without_mutation() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let issue = configured(&mut store);
    bind_source(&mut store, &issue);
    let (operation, context) = claim(&store, &issue, "developer");
    store
        .update_playbook(issue.number, &operation, &context, "Claim work", 11)
        .unwrap();
    let before = store.playbook(issue.number).unwrap();
    let previous = store.get(issue.number).unwrap();
    let roster = Roster::new([("codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc".into(), None)]);
    let error = store
        .edit_in(
            issue.number,
            fields::Edit {
                assigned: Some(Some("codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc".into())),
                note: "Reassign live work".into(),
                ..fields::Edit::default()
            },
            Who::User,
            12,
            &roster,
        )
        .unwrap_err();
    assert!(error.to_string().contains("running work"), "{error}");
    assert_eq!(store.playbook(issue.number).unwrap(), before);
    assert_eq!(store.get(issue.number).unwrap(), previous);
}

/* REQ-060: active-release clarify assignment consumes WIP before a Start;
creation and reassignment refuse atomically until the prior work is handed back. */
#[test]
fn defined_clarify_assignment_enforces_wip_before_second_start() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let first = configured(&mut store);
    let actor_id = first.assigned.clone().unwrap();
    let roster = Roster::new([(actor_id.clone(), Some("clarify".into()))]);
    let mut workflow = store.playbook(first.number).unwrap().configuration;
    let phase = workflow
        .states
        .iter_mut()
        .find(|state| state.id == first.state)
        .unwrap();
    phase.wip = true;
    phase.rules = vec![crate::workflow::AssignRule {
        field: crate::workflow::AssigneeField::Assigned,
        roles: vec!["clarify".into()],
    }];
    workflow.delivery[0].roles = vec!["clarify".into()];
    store
        .save_workflow(1, workflow, &BTreeMap::new(), 3, &|_| true)
        .unwrap();
    store
        .update_playbook(
            first.number,
            &Operation {
                expected_version: 0,
                action: Action::Adopt {
                    configuration_version: 2,
                },
            },
            &sender(&first),
            "Adopt active clarify phase",
            4,
        )
        .unwrap();
    let new = || NewIssue {
        title: "Second clarification".into(),
        criteria: vec!["Clarify".into()],
        assigned: Some(actor_id.clone()),
        release: first.release.clone(),
        ..NewIssue::default()
    };
    let before_all = store.all().unwrap();
    assert!(
        store.create_in(new(), Who::User, 5, &roster).is_err(),
        "second active assignment must be refused at creation"
    );
    assert_eq!(store.all().unwrap(), before_all);
    let mut queued = new();
    queued.assigned = None;
    let second = store.create_in(queued, Who::User, 6, &roster).unwrap();
    bind_source(&mut store, &first);
    bind_source(&mut store, &second);
    let before = store.get(second.number).unwrap();
    let error = store
        .edit_in(
            second.number,
            fields::Edit {
                assigned: Some(Some(actor_id.clone())),
                note: "Assign busy clarifier".into(),
                ..fields::Edit::default()
            },
            Who::User,
            10,
            &roster,
        )
        .unwrap_err();
    assert!(error.to_string().contains("WIP 1"), "{error}");
    assert_eq!(store.get(second.number).unwrap(), before);
    let (start, actor) = claim(&store, &first, "clarify");
    store
        .update_playbook(first.number, &start, &actor, "Start first", 11)
        .unwrap();
    let book = store.playbook(first.number).unwrap();
    let delivery::Execution::Running {
        attempt_version, ..
    } = book.steps[0].execution
    else {
        panic!("running");
    };
    store
        .update_playbook(
            first.number,
            &Operation {
                expected_version: book.version,
                action: Action::Complete {
                    step: "inspect".into(),
                    attempt_version,
                    source_revision: "checked-source".into(),
                    result: delivery::Outcome::Pass,
                    evidence: "Done".into(),
                },
            },
            &actor,
            "Complete clarification",
            12,
        )
        .unwrap();
    store
        .edit_in(
            first.number,
            fields::Edit {
                assigned: Some(None),
                note: "Hand back finished work".into(),
                ..fields::Edit::default()
            },
            Who::User,
            13,
            &roster,
        )
        .unwrap();
    let second = store
        .edit_in(
            second.number,
            fields::Edit {
                assigned: Some(Some(actor_id)),
                note: "Assign next clarification".into(),
                ..fields::Edit::default()
            },
            Who::User,
            14,
            &roster,
        )
        .unwrap();
    let (start, actor) = claim(&store, &second, "clarify");
    store
        .update_playbook(second.number, &start, &actor, "Start next", 15)
        .unwrap();
    assert!(matches!(
        store.playbook(second.number).unwrap().steps[0].execution,
        delivery::Execution::Running { .. }
    ));
}

/* REQ-060: separately adopted pinned snapshots can retain existing assignments;
Start still refuses a second running attempt atomically, preserving exemptions. */
#[test]
fn mixed_pinned_clarify_starts_preserve_atomic_wip_defense() {
    for (role, wip, refused) in [
        ("clarify", true, true),
        ("project-manager", true, false),
        ("clarify", false, false),
    ] {
        let dir = folder();
        let mut store = IssueStore::open(dir.path()).unwrap();
        let first = configured(&mut store);
        let actor_id = first.assigned.clone().unwrap();
        let second = store
            .create_in(
                NewIssue {
                    title: "Previously queued clarification".into(),
                    criteria: vec!["Clarify".into()],
                    assigned: Some(actor_id.clone()),
                    release: first.release.clone(),
                    ..NewIssue::default()
                },
                Who::User,
                3,
                &Roster::new([(actor_id, Some(role.into()))]),
            )
            .unwrap();
        let mut workflow = store.playbook(first.number).unwrap().configuration;
        let phase = workflow
            .states
            .iter_mut()
            .find(|state| state.id == first.state)
            .unwrap();
        phase.wip = wip;
        phase.rules = vec![crate::workflow::AssignRule {
            field: crate::workflow::AssigneeField::Assigned,
            roles: vec![role.into()],
        }];
        workflow.delivery[0].roles = vec![role.into()];
        store
            .save_workflow(1, workflow, &BTreeMap::new(), 4, &|_| true)
            .unwrap();
        let adopt = |store: &mut IssueStore, issue: &Issue| {
            let version = store.playbook(issue.number).unwrap().version;
            store
                .update_playbook(
                    issue.number,
                    &Operation {
                        expected_version: version,
                        action: Action::Adopt {
                            configuration_version: 2,
                        },
                    },
                    &sender(issue),
                    "Adopt pinned work policy",
                    5,
                )
                .unwrap();
        };
        adopt(&mut store, &first);
        bind_source(&mut store, &first);
        let (start, actor) = claim(&store, &first, role);
        store
            .update_playbook(first.number, &start, &actor, "Start first", 11)
            .unwrap();
        // The second issue was still pinned to the original non-WIP queue when
        // the first started. Adoption preserves the existing assignment.
        adopt(&mut store, &second);
        bind_source(&mut store, &second);
        let before_issue = store.get(second.number).unwrap();
        let before_book = store.playbook(second.number).unwrap();
        let before_handoffs = store.handoffs(second.number).unwrap();
        let first_book = store.playbook(first.number).unwrap();
        assert!(matches!(
            first_book.steps[0].execution,
            delivery::Execution::Running { .. }
        ));
        let (start, actor) = claim(&store, &second, role);
        let result = store.update_playbook(
            second.number,
            &start,
            &actor,
            "Second simultaneous start",
            12,
        );
        if refused {
            let error = result.unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("already holds issue #{}", first.number)),
                "{error}"
            );
            assert_eq!(store.get(second.number).unwrap(), before_issue);
            assert_eq!(store.playbook(second.number).unwrap(), before_book);
            assert_eq!(store.handoffs(second.number).unwrap(), before_handoffs);
        } else {
            result.unwrap();
            assert!(matches!(
                store.playbook(second.number).unwrap().steps[0].execution,
                delivery::Execution::Running { .. }
            ));
        }
        assert_eq!(store.playbook(first.number).unwrap(), first_book);
        if refused {
            let delivery::Execution::Running {
                attempt_version, ..
            } = first_book.steps[0].execution
            else {
                panic!("first attempt must be running");
            };
            store
                .update_playbook(
                    first.number,
                    &Operation {
                        expected_version: first_book.version,
                        action: Action::Complete {
                            step: "inspect".into(),
                            attempt_version,
                            source_revision: "checked-source".into(),
                            result: delivery::Outcome::Pass,
                            evidence: "Done".into(),
                        },
                    },
                    &actor,
                    "Complete first",
                    13,
                )
                .unwrap();
            store
                .edit_in(
                    first.number,
                    fields::Edit {
                        assigned: Some(None),
                        note: "Hand back first".into(),
                        ..fields::Edit::default()
                    },
                    Who::User,
                    14,
                    &Roster::new([(first.assigned.clone().unwrap(), Some(role.into()))]),
                )
                .unwrap();
            let (start, actor) = claim(&store, &second, role);
            store
                .update_playbook(second.number, &start, &actor, "Start after handoff", 15)
                .unwrap();
            assert!(matches!(
                store.playbook(second.number).unwrap().steps[0].execution,
                delivery::Execution::Running { .. }
            ));
        }
    }
}

/* REQ-060: retrying a failed developer step preserves another contributor's
still-passed work, including its exclusion from independent review after restart. */
#[test]
fn retry_keeps_authors_of_other_passed_developer_steps() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let first = configured(&mut store);
    let first_actor = first.assigned.clone().unwrap();
    let second_actor = "claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let reviewer = "codex:cccccccc-cccc-4ccc-8ccc-cccccccccccc";
    let mut workflow = store.playbook(first.number).unwrap().configuration;
    workflow
        .states
        .iter_mut()
        .find(|state| state.id == first.state)
        .unwrap()
        .rules = vec![crate::workflow::AssignRule {
        field: crate::workflow::AssigneeField::Assigned,
        roles: vec!["developer".into()],
    }];
    workflow.delivery[0].roles = vec!["developer".into()];
    let mut another = workflow.delivery[0].clone();
    another.id = "another".into();
    workflow.delivery.push(another);
    store
        .save_workflow(1, workflow, &BTreeMap::new(), 3, &|_| true)
        .unwrap();
    store
        .update_playbook(
            first.number,
            &Operation {
                expected_version: 0,
                action: Action::Adopt {
                    configuration_version: 2,
                },
            },
            &sender(&first),
            "Adopt two developer steps",
            4,
        )
        .unwrap();
    bind_source(&mut store, &first);
    let execute = |store: &mut IssueStore, issue: &Issue, step: &str, outcome| {
        let (mut start, mut actor) = claim(store, issue, "developer");
        actor.assignees.insert(
            crate::workflow::AssigneeField::Assigned,
            issue.assigned.clone().unwrap(),
        );
        if let Action::Start { step: target, .. } = &mut start.action {
            *target = step.into();
        }
        store
            .update_playbook(
                issue.number,
                &start,
                &actor,
                "Start developer contribution",
                11,
            )
            .unwrap();
        let book = store.playbook(issue.number).unwrap();
        let execution = &book.steps.iter().find(|s| s.id == step).unwrap().execution;
        let delivery::Execution::Running {
            attempt_version, ..
        } = execution
        else {
            panic!("expected running attempt");
        };
        store
            .update_playbook(
                issue.number,
                &Operation {
                    expected_version: book.version,
                    action: Action::Complete {
                        step: step.into(),
                        attempt_version: *attempt_version,
                        source_revision: "checked-source".into(),
                        result: outcome,
                        evidence: "Actual contributor evidence".into(),
                    },
                },
                &actor,
                "Complete developer contribution",
                12,
            )
            .unwrap();
        actor
    };
    execute(&mut store, &first, "inspect", delivery::Outcome::Pass);
    let second = store
        .edit_in(
            first.number,
            fields::Edit {
                assigned: Some(Some(second_actor.into())),
                note: "Assign independent remaining work".into(),
                ..fields::Edit::default()
            },
            Who::User,
            13,
            &Roster::new([(second_actor.into(), Some("developer".into()))]),
        )
        .unwrap();
    let actor = execute(&mut store, &second, "another", delivery::Outcome::NotPass);
    let before = store.get(first.number).unwrap();
    let book = store.playbook(first.number).unwrap();
    let retained = book
        .steps
        .iter()
        .find(|s| s.id == "inspect")
        .unwrap()
        .clone();
    assert!(matches!(
        retained.execution,
        delivery::Execution::Passed { .. }
    ));
    assert!(before.independent_reviewer(reviewer));
    store
        .update_playbook(
            first.number,
            &Operation {
                expected_version: book.version,
                action: Action::Retry {
                    step: "another".into(),
                    reason: "Retry only failed work".into(),
                },
            },
            &actor,
            "Retry failed step",
            14,
        )
        .unwrap();
    let retried = store.get(first.number).unwrap();
    assert_eq!(
        retried.authorship, before.authorship,
        "retry cannot erase a retained passed contributor"
    );
    assert_eq!(
        store
            .playbook(first.number)
            .unwrap()
            .steps
            .iter()
            .find(|s| s.id == "inspect")
            .unwrap(),
        &retained
    );
    execute(&mut store, &retried, "another", delivery::Outcome::Pass);
    let complete = store.get(first.number).unwrap();
    assert!(!complete.independent_reviewer(&first_actor));
    assert!(!complete.independent_reviewer(second_actor));
    assert!(complete.independent_reviewer(reviewer));
    drop(store);
    let restored = IssueStore::open(dir.path())
        .unwrap()
        .get(first.number)
        .unwrap();
    assert_eq!(restored.authorship, complete.authorship);
    assert!(!restored.independent_reviewer(&first_actor));
    assert!(!restored.independent_reviewer(second_actor));
    let mut store = IssueStore::open(dir.path()).unwrap();
    let mut configuration = store.playbook(first.number).unwrap().configuration;
    configuration.delivery[0].label = "Updated inspection".into();
    store
        .save_workflow(2, configuration, &BTreeMap::new(), 20, &|_| true)
        .unwrap();
    let book = store.playbook(first.number).unwrap();
    let adopted = store
        .update_playbook(
            first.number,
            &Operation {
                expected_version: book.version,
                action: Action::Adopt {
                    configuration_version: 3,
                },
            },
            &sender(&restored),
            "Adopt changed source configuration",
            21,
        )
        .unwrap();
    assert!(adopted.authorship.starts_with(&restored.authorship));
    assert!(
        !adopted.independent_reviewer(reviewer),
        "adoption requires new current author proof"
    );
}
