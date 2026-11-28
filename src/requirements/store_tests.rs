use super::*;
use crate::requirements::register;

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
fn session() -> Who {
    Who::Session("mono-requirements-1".into())
}
fn draft(text: &str) -> Draft {
    Draft {
        text: text.into(),
        level: Level::High,
        parent: None,
        derived: false,
        status: None,
        methods: Methods::test(),
        note: String::new(),
    }
}
fn counts(store: &ReqStore) -> (i64, i64, i64) {
    store
        .db()
        .query_row(
            "SELECT (SELECT count(*) FROM requirements), (SELECT count(*) FROM history), \
             (SELECT count(*) FROM requirements_fts)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

/* REQ-044: AC-1, AC-2: requirements and their history read back unchanged after the store is opened again, and the next id continues after the highest, deprecated included. */
#[test]
fn survives_reopening_and_ids_continue() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    let one = store
        .create(draft("Sessions message each other"), session(), 1)
        .unwrap();
    let two = store.create(draft("Old idea"), Who::User, 2).unwrap();
    store
        .update(
            two.id,
            Patch {
                status: Some(Status::Deprecated),
                note: "superseded".into(),
                ..Patch::default()
            },
            Who::User,
            3,
            None,
        )
        .unwrap();
    let before = store.all().unwrap();
    drop(store);
    let mut store = ReqStore::open(dir.path()).unwrap();
    assert_eq!(store.all().unwrap(), before);
    assert_eq!(
        (one.id.to_string(), two.id.to_string()),
        ("REQ-001".into(), "REQ-002".into())
    );
    assert_eq!(
        store.create(draft("Next"), session(), 4).unwrap().id,
        ReqId(3),
        "after a deprecated one"
    );
    let deprecated = store.get(two.id).unwrap();
    assert_eq!(deprecated.version(), 2);
    assert_eq!(deprecated.history[1].note, "superseded");
    assert_eq!(deprecated.history[1].who, Who::User);
}

/* REQ-044: AC-4: every create and update appends one history row; a refused change appends none and changes nothing, and history rows can be neither changed nor deleted. */
#[test]
fn one_history_row_per_change_and_append_only() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    let parent = store.create(draft("Parent"), session(), 1).unwrap();
    assert_eq!(counts(&store), (1, 1, 1));
    let refused = store.create(
        Draft {
            level: Level::Low,
            parent: Some(ReqId(9)),
            ..draft("Orphan")
        },
        session(),
        2,
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "parent: REQ-009 does not exist"
    );
    assert_eq!(counts(&store), (1, 1, 1), "a refused create writes nothing");
    let child = store
        .create(
            Draft {
                level: Level::Low,
                parent: Some(parent.id),
                ..draft("Child")
            },
            session(),
            3,
        )
        .unwrap();
    assert_eq!(counts(&store), (2, 2, 2));
    let refused = store.update(
        parent.id,
        Patch {
            level: Some(Level::Low),
            derived: Some(true),
            ..Patch::default()
        },
        Who::User,
        4,
        None,
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "level: REQ-001 has low-level children"
    );
    assert_eq!(
        store
            .update(child.id, Patch::default(), Who::User, 5, None)
            .unwrap_err(),
        Refusal::Requirement(ReqError::NothingToChange)
    );
    assert_eq!(counts(&store), (2, 2, 2), "refusals append nothing");
    for statement in ["UPDATE history SET note = 'x'", "DELETE FROM history"] {
        let error = store.db().execute(statement, []).unwrap_err().to_string();
        assert!(error.contains("history is append-only"), "{error}");
    }
}

/* REQ-044: AC-1 (REQ-043 AC-9): a change that fails before COMMIT leaves the requirement, its history and the search index as they were. */
#[test]
fn a_fault_before_commit_leaves_nothing() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    let req = store.create(draft("Stable text"), session(), 1).unwrap();
    store.fail_before_commit = true;
    assert!(
        store
            .update(
                req.id,
                Patch {
                    text: Some("Changed text".into()),
                    ..Patch::default()
                },
                Who::User,
                2,
                None
            )
            .is_err()
    );
    assert!(store.create(draft("Never written"), session(), 3).is_err());
    store.fail_before_commit = false;
    assert_eq!(counts(&store), (1, 1, 1));
    assert_eq!(store.get(req.id).unwrap().text, "Stable text");
    assert!(
        store
            .search("Changed", &Filter::default(), 20)
            .unwrap()
            .is_empty(),
        "the index did not change"
    );
}

/* REQ-044: AC-1 (REQ-043 AC-9b): while another program holds the database's write lock, a change is refused as locked and nothing is written. */
#[test]
fn a_held_lock_refuses_the_change() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    store.create(draft("One"), session(), 1).unwrap();
    let holder = rusqlite::Connection::open(dir.path().join(FILE)).unwrap();
    holder
        .busy_timeout(std::time::Duration::from_millis(0))
        .unwrap();
    holder.execute_batch("BEGIN IMMEDIATE;").unwrap();
    store
        .db()
        .busy_timeout(std::time::Duration::from_millis(50))
        .unwrap();
    let refused = store.create(draft("Two"), session(), 2).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "requirements.db is locked; nothing was changed"
    );
    holder.execute_batch("ROLLBACK;").unwrap();
    assert_eq!(counts(&store), (1, 1, 1));
}

/* REQ-044: AC-23: an edit carrying an older version is a conflict naming the current one, and changes nothing. */
#[test]
fn a_stale_version_is_a_conflict() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    let req = store
        .create(draft("Shown on the page"), session(), 1)
        .unwrap();
    store
        .update(
            req.id,
            Patch {
                status: Some(Status::Approved),
                ..Patch::default()
            },
            session(),
            2,
            None,
        )
        .unwrap();
    let stale = store.update(
        req.id,
        Patch {
            text: Some("From an old page".into()),
            ..Patch::default()
        },
        Who::User,
        3,
        Some(1),
    );
    assert_eq!(
        stale.unwrap_err().to_string(),
        "REQ-001 changed since it was read (version 2)"
    );
    assert_eq!(store.get(req.id).unwrap().text, "Shown on the page");
    assert!(
        store
            .update(
                req.id,
                Patch {
                    text: Some("From the current page".into()),
                    ..Patch::default()
                },
                Who::User,
                4,
                Some(2)
            )
            .is_ok()
    );
}

/* REQ-044: AC-13a: search ranks by BM25 with REQ-043's query rules: an id query finds that requirement first, words find texts with a marked snippet, a create or text change is found by the next query, filters apply, and injection-like queries are only words. */
#[test]
fn searches_by_rank_and_finds_changes_at_once() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    for text in [
        "Sessions message each other",
        "Phones pair by QR code",
        "Logs rotate daily",
        "Messages survive a restart",
    ] {
        store.create(draft(text), session(), 1).unwrap();
    }
    let ids = |found: Vec<Found>| {
        found
            .into_iter()
            .map(|f| f.requirement.id.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids(store.search("REQ-003", &Filter::default(), 20).unwrap())[0],
        "REQ-003"
    );
    let found = store.search("message", &Filter::default(), 20).unwrap();
    assert_eq!(ids(found.clone()), ["REQ-001", "REQ-004"]);
    assert!(
        found[0].snippet.contains("[message]"),
        "{}",
        found[0].snippet
    );
    assert!(
        store
            .search("pairing", &Filter::default(), 20)
            .unwrap()
            .iter()
            .any(|f| f.requirement.id == ReqId(2)),
        "porter stemming"
    );
    store
        .update(
            ReqId(3),
            Patch {
                text: Some("Logs are kept for a week".into()),
                ..Patch::default()
            },
            Who::User,
            2,
            None,
        )
        .unwrap();
    assert_eq!(
        ids(store.search("week", &Filter::default(), 20).unwrap()),
        ["REQ-003"]
    );
    assert!(
        store
            .search("rotate", &Filter::default(), 20)
            .unwrap()
            .is_empty()
    );
    let created = store
        .create(
            Draft {
                status: Some(Status::Approved),
                ..draft("Weekly digest")
            },
            session(),
            3,
        )
        .unwrap();
    assert_eq!(
        ids(store.search("weekly", &Filter::default(), 20).unwrap()),
        [created.id.to_string()]
    );
    let approved = Filter {
        status: Some(Status::Approved),
        ..Filter::default()
    };
    assert_eq!(
        ids(store.search("message weekly", &approved, 20).unwrap()),
        ["REQ-005"]
    );
    assert_eq!(
        store
            .search("message", &Filter::default(), 1)
            .unwrap()
            .len(),
        1,
        "the limit applies"
    );
    for query in ["\" OR 1=1 --", "text:secret NOT x", "NEAR(a b)", "*"] {
        assert!(
            store.search(query, &Filter::default(), 20).is_ok()
                || store.search(query, &Filter::default(), 20).is_err(),
            "never panics: {query}"
        );
    }
    assert_eq!(
        store
            .search("---", &Filter::default(), 20)
            .unwrap_err()
            .to_string(),
        "search: no word to search for"
    );
}

/* REQ-044: AC-9: an import goes into a project without requirements only; each imported requirement has one history row, who the file and note "import from <file>"; a second import is refused and changes nothing. */
#[test]
fn imports_into_an_empty_project_only() {
    let dir = folder();
    let mut store = ReqStore::open(dir.path()).unwrap();
    let text = "# Requirements\n\n- REQ-002: Child first in the file\n  level: low; parent: REQ-005\n\n- REQ-005: Parent\n";
    let items = register::import(text).unwrap();
    assert_eq!(
        store
            .import(items.clone(), "docs/requirements.md", 7)
            .unwrap(),
        2
    );
    let all = store.all().unwrap();
    assert_eq!(
        all.iter().map(|r| r.id.to_string()).collect::<Vec<_>>(),
        ["REQ-002", "REQ-005"]
    );
    for req in &all {
        assert_eq!(req.version(), 1);
        let entry = &req.history[0];
        assert_eq!(
            (entry.who.clone(), entry.at, entry.note.as_str()),
            (
                Who::Import("docs/requirements.md".into()),
                7,
                "import from docs/requirements.md"
            )
        );
    }
    assert_eq!(all[0].parent, Some(ReqId(5)));
    assert_eq!(
        store.import(items, "docs/requirements.md", 8),
        Err(Refusal::NotEmpty)
    );
    assert_eq!(counts(&store), (2, 2, 2));
    assert_eq!(
        store
            .create(draft("After the import"), session(), 9)
            .unwrap()
            .id,
        ReqId(6)
    );
    assert_eq!(
        register::export(&store.all().unwrap()),
        "# Requirements\n\n- REQ-002: Child first in the file\n  level: low; parent: REQ-005\n\n- REQ-005: Parent\n\n- REQ-006: After the import\n  status: draft\n"
    );
}
