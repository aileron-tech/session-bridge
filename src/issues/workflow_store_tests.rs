//! REQ-048 storage: the v1 -> v2 migration, the saved workflow and its
//! changes, on a real `issues.db`.
use super::*;
use crate::issues::{Verdict, apply_move, fields};
use crate::workflow::{Guard, NoteLabel, Source, StateDef, Transition, states::*};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn dev() -> Who {
    Who::Session("mono-developer-1".into())
}
fn live(name: &str) -> bool {
    ["mono-developer-1", "mono-reviewer-1"].contains(&name)
}
fn any_role(_: &str) -> bool {
    true
}
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    crate::platform::ensure_private_dir(dir.path()).unwrap();
    dir
}
/* REQ-060: current-schema fixtures keep release administration separate from workflow assertions. */
fn seed_release(store: &mut IssueStore) {
    if store.get(0).is_ok() {
        return;
    }
    let card = fields::create(
        0,
        NewIssue {
            title: "Fixture release".into(),
            kind: Kind::Release,
            version: Some(Version::parse("1.0").unwrap()),
            ..NewIssue::default()
        },
        &ReleaseState::Planning.id(),
        Who::User,
        0,
        &fields::Context {
            exists: &|_| false,
            live: &|_| true,
        },
    )
    .unwrap();
    IssueStore::write(&store.db, &card, None).unwrap();
}
/* REQ-060: these workflow-store cases use explicit ruleless pinned stages, retaining their original edge guards. */
fn create_current(store: &mut IssueStore, mut new: NewIssue, at: u64) -> Issue {
    seed_release(store);
    new.release = Some(Version::parse("1.0").unwrap());
    let roster = Roster::new([
        ("mono-developer-1".into(), Some("clarify".into())),
        ("mono-reviewer-1".into(), Some("clarify".into())),
    ]);
    let issue = store.create_in(new, Who::User, at, &roster).unwrap();
    let mut book = store.playbook(issue.number).unwrap();
    for state in &mut book.configuration.states {
        state.rules.clear();
        // REQ-060: the historical fixture explicitly queues start assignments.
        if state.start {
            state.wip = false;
        }
    }
    // This is the explicit historical snapshot under test, not a public workflow save.
    let json = serde_json::to_string(&book).unwrap();
    store
        .db
        .execute(
            "UPDATE playbooks SET json=?2 WHERE number=?1",
            params![issue.number, json],
        )
        .unwrap();
    issue
}
fn new_issue(title: &str, requirements: &[&str], waits_for: Option<u32>) -> NewIssue {
    NewIssue {
        title: title.into(),
        criteria: vec!["It works".into()],
        assigned: Some("mono-developer-1".into()),
        requirements: requirements.iter().map(|r| (*r).to_owned()).collect(),
        waits_for,
        note: format!("{title} noted"),
        ..NewIssue::default()
    }
}
fn go(to: &str, note: &str) -> Move {
    Move {
        to: st(to),
        note: note.into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}

/// Every row of the tables a migration must keep, as text, in a fixed
/// order.
fn dump(db: &Connection) -> Vec<String> {
    let mut out = Vec::new();
    for query in [
        "SELECT number, title, criteria, state, owner, reviewer, qa_owner, next_step, blocker, \
         waits_for, priority, created_at, updated_at FROM issues ORDER BY number",
        "SELECT id, number, at, who_kind, who, kind, from_state, to_state, result, note, \
         evidence, commit_ref FROM history ORDER BY id",
        "SELECT number, req_id, rowid FROM links ORDER BY rowid",
        "SELECT rowid, title, criteria, next_step, blocker, reqs, notes FROM issues_fts ORDER BY rowid",
        "SELECT name, seq FROM sqlite_sequence ORDER BY name",
    ] {
        let mut statement = db.prepare(query).unwrap();
        let columns = statement.column_count();
        let rows = statement
            .query_map([], |r| {
                (0..columns)
                    .map(|i| {
                        r.get::<_, rusqlite::types::Value>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        for row in rows {
            out.push(row.unwrap().join("|"));
        }
        out.push("--".into());
    }
    out
}
fn user_version(db: &Connection) -> i64 {
    db.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

/// A schema v1 `issues.db` written by REQ-043's code path: issues with
/// links, a wait, edits and moves by a session and the user, and their
/// search index.
fn v1_store(dir: &Path) -> IssueStore {
    let db = project_store::open_db(&dir.join(FILE), &[SCHEMA_V1]).unwrap();
    let mut store = IssueStore {
        db,
        fail_before_commit: false,
    };
    let mut default = default_workflow();
    for state in &mut default.states {
        state.rules.clear();
    }
    let start = st(DEFINED);
    let context_exists = |n: u32| n <= 3;
    let context = fields::Context {
        exists: &context_exists,
        live: &live,
    };
    let mut issues = Vec::new();
    for (n, new) in [
        new_issue("Lost quokka", &["REQ-043"], None),
        new_issue("Wombat export", &["REQ-043", "REQ-044"], Some(1)),
        new_issue("Pangolin page", &[], None),
    ]
    .into_iter()
    .enumerate()
    {
        let number = u32::try_from(n + 1).unwrap();
        let issue = fields::create(number, new, &start, dev(), 10 + n as u64, &context).unwrap();
        let tx = store.db.transaction().unwrap();
        IssueStore::write_legacy(&tx, &issue, None).unwrap();
        tx.commit().unwrap();
        issues.push(issue);
    }
    let steps: [(usize, Mover, Move); 4] = [
        (0, Mover::new(dev(), Vec::new()), go(IN_PROGRESS, "started")),
        (0, Mover::new(dev(), Vec::new()), go(REVIEW, "diff ready")),
        (1, Mover::User, go(IN_PROGRESS, "the user starts it")),
        (2, Mover::User, go(CLOSED, "not needed")),
    ];
    for (at, (i, mover, change)) in steps.into_iter().enumerate() {
        let before = issues[i].clone();
        let next = apply_move(&default, &before, &mover, change, 20 + at as u64).unwrap();
        let tx = store.db.transaction().unwrap();
        IssueStore::write_legacy(&tx, &next, Some(&before)).unwrap();
        tx.commit().unwrap();
        issues[i] = next;
    }
    assert_eq!(user_version(&store.db), 1);
    store
}

/// A workflow without `defined` and `in-progress`: todo (start) -> doing
/// -> review -> done, a reviewer guard, and `*open -> dropped`.
fn custom() -> Workflow {
    let state = |id: &str, label: &str, start: bool, open: bool| StateDef {
        id: st(id),
        label: label.into(),
        start,
        open,
        rules: Vec::new(),
        release: false,
        wip: true,
    };
    let edge = |from: Source, to: &str, guard: Guard| Transition {
        from,
        to: st(to),
        guard,
    };
    Workflow {
        delivery: Vec::new(),
        states: vec![
            state("todo", "To do", true, true),
            state("doing", "Doing", false, true),
            state(REVIEW, "Review", false, true),
            state("done", "Done", false, false),
            state("dropped", "Dropped", false, false),
        ],
        transitions: vec![
            edge(
                Source::State(st("todo")),
                "doing",
                Guard {
                    owner: true,
                    ..Guard::default()
                },
            ),
            edge(Source::State(st("doing")), REVIEW, Guard::default()),
            edge(
                Source::State(st(REVIEW)),
                "done",
                Guard {
                    result: Some(Verdict::Pass),
                    roles: vec!["reviewer".into()],
                    ..Guard::default()
                },
            ),
            edge(
                Source::AnyOpen,
                "dropped",
                Guard {
                    note_label: NoteLabel::Reason,
                    ..Guard::default()
                },
            ),
        ],
    }
}
fn moves(pairs: &[(&str, &str)]) -> BTreeMap<StateId, StateId> {
    pairs.iter().map(|(a, b)| (st(a), st(b))).collect()
}

/* REQ-048: AC-5: a schema 1 issues.db from REQ-043 is migrated once to
schema 2 with every issue, history row, link, search entry and sequence
byte-equal; search still finds the same issues; history stays append-only
and the search triggers still work; the default workflow applies. */
#[test]
/* REQ-059: v5 initializes delivery without changing historical issue rows. */
fn migrates_a_v1_database_unchanged() {
    let dir = folder();
    let v1 = v1_store(dir.path());
    let before = dump(&v1.db);
    // Ranked as REQ-043's search ranks, on the v1 index itself.
    let ranked = |db: &Connection| -> Vec<u32> {
        db.prepare(
            "SELECT rowid FROM issues_fts WHERE issues_fts MATCH ?1 \
             ORDER BY bm25(issues_fts, 10, 4, 2, 2, 3, 1), rowid",
        )
        .unwrap()
        .query_map([board::fts_query("quokka wombat started").unwrap()], |r| {
            r.get(0)
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    };
    let found_before = ranked(&v1.db);
    assert_eq!(found_before, [1, 2]);
    drop(v1);

    let mut store = IssueStore::open(dir.path()).unwrap();
    assert_eq!(
        user_version(&store.db),
        7,
        "workflow, releases, goal, delivery, assignment and authorship state"
    );
    assert_eq!(dump(&store.db), before);
    let found: Vec<u32> = store
        .search("quokka wombat started", &board::Filter::default(), 20)
        .unwrap()
        .iter()
        .map(|f| f.issue.number)
        .collect();
    assert_eq!(found, found_before);
    assert_eq!(ranked(&store.db), found_before);
    for statement in ["UPDATE history SET note = 'x'", "DELETE FROM history"] {
        let refused = store.db.execute(statement, []).unwrap_err().to_string();
        assert!(refused.contains("append-only"), "{refused}");
    }
    let saved = store.saved_workflow().unwrap();
    assert_eq!(
        (saved.workflow, saved.version, saved.default),
        (default_workflow(), 0, true)
    );
    // The rebuilt tables keep their triggers, references and numbering.
    // Owned by another session: the developer already works on #2, and a
    // session works on one issue at a time (REQ-043 A-2 W-8).
    let numbat = NewIssue {
        assigned: Some("mono-reviewer-1".into()),
        ..new_issue("Numbat notes", &["REQ-045"], Some(2))
    };
    for number in [1, 2, 3] {
        assert!(
            store.get(number).unwrap().assigned.is_none(),
            "legacy names are not rebound"
        );
    }
    let fourth = create_current(&mut store, numbat, 40);
    assert_eq!(fourth.number, 4);
    store
        .move_issue(4, go(IN_PROGRESS, "aardvark seen"), Mover::User, 41, None)
        .unwrap();
    // One word from each trigger: the issue row, its link, its history.
    for word in ["numbat", "045", "aardvark"] {
        let hits: Vec<u32> = store
            .search(word, &board::Filter::default(), 20)
            .unwrap()
            .iter()
            .map(|f| f.issue.number)
            .collect();
        assert_eq!(hits, [4], "{word}");
    }
    assert!(
        store
            .db
            .execute(
                "INSERT INTO links (number, req_id) VALUES (99, 'REQ-001')",
                []
            )
            .is_err(),
        "foreign keys are on again"
    );
    drop(store);
    let again = IssueStore::open(dir.path()).unwrap();
    assert_eq!(user_version(&again.db), 7);
    assert_eq!(again.get(4).unwrap().history.len(), 2);
}

/* REQ-048: AC-5: a migration that fails before COMMIT, or that would leave
a broken reference, leaves the schema 1 file unchanged; a newer schema is
still refused. */
#[test]
fn a_failed_migration_leaves_v1_unchanged() {
    let dir = folder();
    let before = dump(&v1_store(dir.path()).db);
    let path = dir.path().join(FILE);
    let fault = format!("{SCHEMA_V2}\nINSERT INTO no_such_table VALUES (1);");
    assert!(project_store::open_db(&path, &[SCHEMA_V1, &fault]).is_err());
    let broken = format!("{SCHEMA_V2}\nINSERT INTO links (number, req_id) VALUES (99, 'REQ-001');");
    let refused = project_store::open_db(&path, &[SCHEMA_V1, &broken])
        .unwrap_err()
        .to_string();
    assert!(refused.contains("broken reference in links"), "{refused}");
    let v1 = project_store::open_db(&path, &[SCHEMA_V1]).unwrap();
    assert_eq!(user_version(&v1), 1);
    assert_eq!(dump(&v1), before);
    v1.execute_batch("PRAGMA user_version = 99;").unwrap();
    drop(v1);
    assert!(matches!(
        IssueStore::open(dir.path()),
        Err(StoreError::Newer { found: 99, .. })
    ));
}

/* REQ-048: AC-5, AC-6: a saved workflow survives reopening the store with
its version and history; a stale version or an invalid workflow is refused
with every error and nothing changes. */
#[test]
fn saves_a_workflow_once_per_version() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    let saved = store
        .save_workflow(0, custom(), &BTreeMap::new(), 5, &any_role)
        .unwrap();
    assert_eq!((saved.version, saved.default), (1, false));
    let stale = store
        .save_workflow(0, default_workflow(), &BTreeMap::new(), 6, &any_role)
        .unwrap_err();
    assert_eq!(stale, Refusal::WorkflowConflict { current: 1 });
    let mut invalid = custom();
    invalid.states[0].start = false;
    invalid.states[1].label = String::new();
    let Refusal::Workflow(problems) = store
        .save_workflow(1, invalid, &BTreeMap::new(), 6, &any_role)
        .unwrap_err()
    else {
        panic!("not a workflow refusal")
    };
    assert_eq!(
        problems.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        [
            "State doing: label is 1 to 40 characters, no control characters",
            "No start state"
        ]
    );
    drop(store);
    let mut store = IssueStore::open(dir.path()).unwrap();
    let read = store.saved_workflow().unwrap();
    assert_eq!((read.workflow, read.version), (custom(), 1));
    store
        .save_workflow(1, default_workflow(), &BTreeMap::new(), 7, &any_role)
        .unwrap();
    let history: Vec<(i64, i64, String)> = store
        .db
        .prepare("SELECT version, at, who FROM workflow_history ORDER BY version")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(history, [(1, 5, "user".into()), (2, 7, "user".into())]);
    let refused = store
        .db
        .execute("DELETE FROM workflow_history", [])
        .unwrap_err()
        .to_string();
    assert!(refused.contains("append-only"), "{refused}");
    // New issues start in the saved workflow's start state.
    store
        .save_workflow(2, custom(), &BTreeMap::new(), 8, &any_role)
        .unwrap();
    let created = create_current(&mut store, new_issue("Fresh", &[], None), 9);
    assert_eq!(created.state, st("todo"));
}

/* REQ-048: AC-7: removing states that hold issues is refused naming each
and its count until a target is given; then the save moves them in the
same transaction, one `workflow` history entry each by the user; a fault
before COMMIT leaves the workflow and the issues unchanged. */
#[test]
fn removing_states_moves_their_issues_in_one_transaction() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    for title in ["One", "Two", "Three"] {
        create_current(&mut store, new_issue(title, &[], None), 1);
    }
    store
        .move_issue(2, go(IN_PROGRESS, "start"), Mover::User, 2, None)
        .unwrap();
    store
        .move_issue(3, go(CLOSED, "not needed"), Mover::User, 2, None)
        .unwrap();
    let Refusal::Workflow(problems) = store
        .save_workflow(0, custom(), &BTreeMap::new(), 3, &any_role)
        .unwrap_err()
    else {
        panic!("not a workflow refusal")
    };
    assert_eq!(
        problems.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        [
            "State closed: is removed but holds 1 issue; choose a state for them",
            "State defined: is removed but holds 1 issue; choose a state for them",
            "State in-progress: is removed but holds 1 issue; choose a state for them",
        ]
    );
    let mapping = moves(&[
        (DEFINED, "todo"),
        (IN_PROGRESS, "doing"),
        (CLOSED, "dropped"),
    ]);
    let before = dump(&store.db);
    store.fail_before_commit = true;
    assert!(
        store
            .save_workflow(0, custom(), &mapping, 3, &any_role)
            .is_err()
    );
    store.fail_before_commit = false;
    assert_eq!(dump(&store.db), before);
    assert!(store.saved_workflow().unwrap().default);

    let plan = store
        .check_workflow(&custom(), &mapping, &any_role)
        .unwrap()
        .unwrap();
    assert_eq!(plan.moving.values().sum::<usize>(), 3);
    store
        .save_workflow(0, custom(), &mapping, 4, &any_role)
        .unwrap();
    for (number, from, to) in [
        (1, DEFINED, "todo"),
        (2, IN_PROGRESS, "doing"),
        (3, CLOSED, "dropped"),
    ] {
        let issue = store.get(number).unwrap();
        assert_eq!(issue.state, st(to));
        let entry = issue.history.last().unwrap();
        assert_eq!(
            (
                entry.kind,
                &entry.who,
                entry.from.clone(),
                entry.to.clone(),
                entry.note.as_str(),
                entry.at
            ),
            (
                ChangeKind::Workflow,
                &Who::User,
                Some(st(from)),
                Some(st(to)),
                format!("workflow changed: {from} removed").as_str(),
                4
            )
        );
    }
    assert_eq!(
        store.state_counts().unwrap(),
        BTreeMap::from([(st("todo"), 1), (st("doing"), 1), (st("dropped"), 1)])
    );
}

/* REQ-048: AC-3, AC-4: moves follow the saved workflow: a pair it does not
list is refused naming it, a role guard refuses a session without the role
and allows one with it and the user; nothing leaves a final state. */
#[test]
fn moves_follow_the_saved_workflow() {
    let dir = folder();
    let mut store = IssueStore::open(dir.path()).unwrap();
    store
        .save_workflow(0, custom(), &BTreeMap::new(), 1, &any_role)
        .unwrap();
    // Each its own owner: a session works on one issue at a time (REQ-043
    // A-2 W-8).
    for (title, owner) in [("One", "mono-developer-1"), ("Two", "mono-reviewer-1")] {
        let new = NewIssue {
            assigned: Some(owner.into()),
            ..new_issue(title, &[], None)
        };
        create_current(&mut store, new, 2);
    }
    let session =
        |roles: &[&str]| Mover::new(dev(), roles.iter().map(|r| (*r).to_owned()).collect());
    let refused = store
        .move_issue(1, go(REVIEW, "skip"), session(&[]), 3, None)
        .unwrap_err();
    assert_eq!(refused.to_string(), "Move todo -> review is not allowed");
    for (to, note) in [("doing", "start"), (REVIEW, "ready")] {
        for number in [1, 2] {
            let assigned = store.get(number).unwrap().assigned.unwrap();
            let actor = Mover::new(Who::Session(assigned), Vec::new());
            store
                .move_issue(number, go(to, note), actor, 3, None)
                .unwrap();
        }
    }
    let pass = |note: &str| Move {
        result: Some(Verdict::Pass),
        ..go("done", note)
    };
    let without = store
        .move_issue(1, pass("ok"), session(&["developer"]), 4, None)
        .unwrap_err();
    assert_eq!(
        without.to_string(),
        "Move review -> done needs role: one of reviewer"
    );
    store
        .move_issue(1, pass("ok"), session(&["reviewer"]), 4, None)
        .unwrap();
    store
        .move_issue(2, pass("ok"), Mover::User, 4, None)
        .unwrap();
    let out = store
        .move_issue(2, go("dropped", "late"), Mover::User, 5, None)
        .unwrap_err();
    assert_eq!(out.to_string(), "Move done -> dropped is not allowed");
}
