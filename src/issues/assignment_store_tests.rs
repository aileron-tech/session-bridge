//! Atomic assignment migration (REQ-060).
use super::*;
use crate::workflow::{AssignRule, AssigneeField};

fn legacy(workflow: Workflow, owner: &str, reviewer: &str) -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let db = project_store::open_db(
        &dir.path().join(FILE),
        &[
            SCHEMA_V1,
            SCHEMA_V2,
            SCHEMA_V3,
            SCHEMA_V4,
            delivery_store::SCHEMA_V5,
        ],
    )
    .unwrap();
    db.execute("INSERT INTO issues(number,title,criteria,state,owner,reviewer,next_step,blocker,priority,created_at,updated_at) VALUES(1,'Legacy','[]','review',?1,?2,'','',1,1,1)", params![owner, reviewer]).unwrap();
    let book = crate::delivery::initialize(workflow, 7, 1);
    IssueStore::write_playbook(&db, 1, &book, None).unwrap();
    db.execute("UPDATE delivery_meta SET initialized=1", [])
        .unwrap();
    (dir, db)
}
fn pinned(fields: &[AssigneeField]) -> Workflow {
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
    }
    workflow
        .states
        .iter_mut()
        .find(|s| s.id.as_str() == "review")
        .unwrap()
        .rules = fields
        .iter()
        .map(|field| AssignRule {
            field: *field,
            roles: vec![],
        })
        .collect();
    workflow
}

#[test]
fn migration_uses_pinned_explicit_slot_and_preserves_audit() {
    /* REQ-060: resolve the old pinned slot without guessing from state names. */
    let id = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let (dir, db) = legacy(pinned(&[AssigneeField::Reviewer]), "old-author", id);
    let event: String = db
        .query_row(
            "SELECT json FROM delivery_events WHERE number=1 AND version=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    drop(db);
    let store = IssueStore::open(dir.path()).unwrap();
    let issue = store.get(1).unwrap();
    assert_eq!(issue.assigned.as_deref(), Some(id));
    assert_eq!(issue.owner.as_deref(), Some("old-author"));
    assert_eq!(issue.reviewer.as_deref(), Some(id));
    let after: String = store
        .db
        .query_row(
            "SELECT json FROM delivery_events WHERE number=1 AND version=0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(after, event);
    assert!(issue.assignment_history.is_empty());
    let backup = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("issues-before-assigned-")
        })
        .unwrap();
    let old = Connection::open(&backup).unwrap();
    assert_eq!(
        old.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        5
    );
    assert!(old.prepare("SELECT assigned FROM issues").is_err());
    assert_eq!(
        old.query_row(
            "SELECT json FROM delivery_events WHERE number=1 AND version=0",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        event
    );
    assert_eq!(
        old.query_row("SELECT reviewer FROM issues WHERE number=1", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap(),
        id
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(backup).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn migration_never_binds_ruleless_or_display_name_assignments() {
    /* REQ-060: no heuristic fallback or name rebinding during migration. */
    for (fields, value) in [
        (vec![], "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
        (vec![AssigneeField::Reviewer], "reviewer-1"),
    ] {
        let (dir, db) = legacy(pinned(&fields), "developer-1", value);
        drop(db);
        let store = IssueStore::open(dir.path()).unwrap();
        assert_eq!(store.get(1).unwrap().assigned, None);
        assert_eq!(store.get(1).unwrap().reviewer.as_deref(), Some(value));
    }
}

#[test]
fn unresolved_declared_slots_preserve_readable_migration() {
    /* REQ-060: unresolved legacy slots are audit, not evidence of identity conflict. */
    for (owner, reviewer) in [
        ("developer-1", "reviewer-1"),
        ("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "reviewer-1"),
    ] {
        let (dir, db) = legacy(
            pinned(&[AssigneeField::Owner, AssigneeField::Reviewer]),
            owner,
            reviewer,
        );
        let old_events: i64 = db
            .query_row("SELECT COUNT(*) FROM delivery_events", [], |r| r.get(0))
            .unwrap();
        drop(db);
        let store =
            IssueStore::open(dir.path()).expect("unresolved names must not block history access");
        let issue = store.get(1).unwrap();
        assert_eq!(issue.assigned, None);
        assert_eq!(issue.owner.as_deref(), Some(owner));
        assert_eq!(issue.reviewer.as_deref(), Some(reviewer));
        assert_eq!(issue.state.as_str(), "review");
        drop(store);
        let reopened = IssueStore::open(dir.path()).unwrap();
        assert_eq!(reopened.get(1).unwrap(), issue);
        let db = Connection::open(dir.path().join(FILE)).unwrap();
        let events: i64 = db
            .query_row("SELECT COUNT(*) FROM delivery_events", [], |r| r.get(0))
            .unwrap();
        assert!(events >= old_events, "migration must retain old evidence");
    }
}

#[test]
fn conflicting_slots_roll_back_schema_and_all_rows() {
    /* REQ-060: failed migration is atomic, including user_version. */
    let (dir, db) = legacy(
        pinned(&[AssigneeField::Owner, AssigneeField::Reviewer]),
        "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        "codex:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
    );
    drop(db);
    assert!(IssueStore::open(dir.path()).is_err());
    let db = Connection::open(dir.path().join(FILE)).unwrap();
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
    assert!(db.prepare("SELECT assigned FROM issues").is_err());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM delivery_events", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn only_manager_or_user_assigns_with_a_release_and_audit_survives_reopen() {
    /* REQ-060: assignment authority, release linkage and provenance commit together. */
    let dir = tempfile::tempdir().unwrap();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let developer = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let manager = "codex:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let roster = Roster::new([
        (developer.into(), Some("clarify".into())),
        (manager.into(), Some("project-manager".into())),
    ]);
    let release = Version::parse("1.0").unwrap();
    store
        .create_in(
            NewIssue {
                title: "Release".into(),
                kind: Kind::Release,
                version: Some(release.clone()),
                ..NewIssue::default()
            },
            Who::User,
            1,
            &roster,
        )
        .unwrap();
    let new = NewIssue {
        title: "Assigned work".into(),
        assigned: Some(developer.into()),
        release: Some(release),
        ..NewIssue::default()
    };
    assert!(
        store
            .create_in(new.clone(), Who::Session(developer.into()), 2, &roster)
            .is_err()
    );
    let issue = store
        .create_in(new, Who::Session(manager.into()), 3, &roster)
        .unwrap();
    assert_eq!(issue.assignment_history.len(), 1);
    assert_eq!(issue.assignment_history[0].session, developer);
    assert_eq!(issue.assignment_history[0].role.as_deref(), Some("clarify"));
    assert!(
        store
            .edit_in(
                issue.number,
                Edit {
                    release: Some(None),
                    note: "unlink".into(),
                    ..Edit::default()
                },
                Who::User,
                4,
                &roster
            )
            .is_err()
    );
    drop(store);
    let store = IssueStore::open(dir.path()).unwrap();
    assert_eq!(store.get(issue.number).unwrap(), issue);
}

/* REQ-060: selecting a future release cannot activate two held issues for one peer. */
#[test]
fn release_priority_and_freeze_refuse_duplicate_future_work_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let target = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let roster = Roster::new([(target.into(), Some("clarify".into()))]);
    for (version, priority) in [("1.0", 1), ("2.0", 2)] {
        store
            .create_in(
                NewIssue {
                    title: format!("Release {version}"),
                    kind: Kind::Release,
                    version: Some(Version::parse(version).unwrap()),
                    priority: Some(priority),
                    ..NewIssue::default()
                },
                Who::User,
                1,
                &roster,
            )
            .unwrap();
    }
    for title in ["Preserved future A", "Preserved future B"] {
        let before = store
            .create_in(
                NewIssue {
                    title: title.into(),
                    criteria: vec!["Preserved work".into()],
                    assigned: Some(target.into()),
                    release: Some(Version::parse("2.0").unwrap()),
                    ..NewIssue::default()
                },
                Who::User,
                2,
                &roster,
            )
            .unwrap();
        // Arrange imported excess work; ordinary future-release execution is forbidden.
        let mut historical = default_workflow();
        for state in &mut historical.states {
            state.rules.clear();
        }
        let next = crate::issues::apply_move(
            &historical,
            &before,
            &Mover::User,
            Move {
                to: StateId::parse("in-progress").unwrap(),
                note: "Historical work".into(),
                result: None,
                evidence: String::new(),
                commit: String::new(),
            },
            3,
        )
        .unwrap();
        let tx = store.db.transaction().unwrap();
        IssueStore::write(&tx, &next, Some(&before)).unwrap();
        IssueStore::sync_delivery(&tx, &next, Some(&before)).unwrap();
        tx.commit().unwrap();
    }
    let before = store.all().unwrap();
    let priority = store
        .edit_in(
            2,
            Edit {
                priority: Some(0),
                note: "Select future release".into(),
                ..Edit::default()
            },
            Who::User,
            4,
            &roster,
        )
        .unwrap_err();
    assert!(
        matches!(priority, Refusal::Issue(IssueError::Wip { .. })),
        "{priority}"
    );
    assert_eq!(store.all().unwrap(), before);
    let freeze = store
        .move_issue_in(
            2,
            Move {
                to: ReleaseState::Frozen.id(),
                note: "Freeze future release".into(),
                result: None,
                evidence: String::new(),
                commit: String::new(),
            },
            Mover::User,
            5,
            None,
            &roster,
        )
        .unwrap_err();
    assert!(
        matches!(freeze, Refusal::Issue(IssueError::Wip { .. })),
        "{freeze}"
    );
    assert_eq!(store.all().unwrap(), before);
    assert_eq!(
        release::active_release(&store.all().unwrap())
            .unwrap()
            .version,
        Version::parse("1.0").unwrap()
    );
}

/* REQ-060: authenticated phase completion and its author proof commit together,
survive restart, and become unknown after a new source binding. */
#[test]
fn current_author_proof_is_atomic_and_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let developer = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let reviewer = "claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let roster = Roster::new([
        (developer.into(), Some("developer".into())),
        (reviewer.into(), Some("reviewer".into())),
    ]);
    let release = Version::parse("1.0.0").unwrap();
    store
        .create_in(
            NewIssue {
                title: "Release".into(),
                kind: Kind::Release,
                version: Some(release.clone()),
                ..Default::default()
            },
            Who::User,
            1,
            &roster,
        )
        .unwrap();
    let issue = store
        .create_in(
            NewIssue {
                title: "Authorship".into(),
                criteria: vec!["Verified".into()],
                release: Some(release),
                ..Default::default()
            },
            Who::User,
            2,
            &roster,
        )
        .unwrap();
    let change = |state: &str| Move {
        to: StateId::parse(state).unwrap(),
        note: "Phase evidence".into(),
        result: Some(crate::workflow::Verdict::Pass),
        evidence: "Verified current work".into(),
        commit: "abcdef1".into(),
    };
    let working = store
        .user_move_in(
            issue.number,
            change("in-progress"),
            3,
            issue.version(),
            &fields::Assignees {
                assigned: Some(Some(developer.into())),
            },
            &roster,
        )
        .unwrap();
    assert!(!working.independent_reviewer(reviewer));
    store.fail_before_commit = true;
    assert!(
        store
            .move_issue_in(
                issue.number,
                change("review"),
                Mover::new(Who::Session(developer.into()), vec!["developer".into()]),
                4,
                Some(working.version()),
                &roster
            )
            .is_err()
    );
    assert_eq!(store.get(issue.number).unwrap(), working);
    store.fail_before_commit = false;
    let reviewed = store
        .move_issue_in(
            issue.number,
            change("review"),
            Mover::new(Who::Session(developer.into()), vec!["developer".into()]),
            4,
            Some(working.version()),
            &roster,
        )
        .unwrap();
    assert!(reviewed.independent_reviewer(reviewer));
    assert!(!reviewed.independent_reviewer(developer));
    drop(store);
    let mut store = IssueStore::open(dir.path()).unwrap();
    assert_eq!(
        store.get(issue.number).unwrap().authorship,
        reviewed.authorship
    );
    let before = store.playbook(issue.number).unwrap();
    let context = crate::delivery::Context {
        actor: crate::delivery::Actor::Admin,
        state: reviewed.state.clone(),
        owner_session: None,
        assignees: BTreeMap::new(),
        can_work: true,
    };
    let changed = store
        .update_playbook(
            issue.number,
            &crate::delivery::Operation {
                expected_version: before.version,
                action: crate::delivery::Action::SetRevision {
                    revision: "new-source".into(),
                },
            },
            &context,
            "Bind new source",
            5,
        )
        .unwrap();
    assert!(changed.authorship.starts_with(&reviewed.authorship));
    assert!(!changed.independent_reviewer(reviewer));
    drop(store);
    assert!(
        !IssueStore::open(dir.path())
            .unwrap()
            .get(issue.number)
            .unwrap()
            .independent_reviewer(reviewer)
    );
}
