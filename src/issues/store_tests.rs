use super::*;
use crate::issues::Verdict;
use crate::workflow::states::*;

// REQ-048 refactor: state ids in place of the fixed State enum.
fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn by(who: Who) -> Mover {
    Mover::new(who, Vec::new())
}

const LIVE: [&str; 2] = ["mono-developer-1", "mono-reviewer-1"];
fn live(name: &str) -> bool {
    LIVE.contains(&name)
}
fn dev() -> Who {
    Who::User
}
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    fs_set(dir.path());
    crate::platform::ensure_private_dir(dir.path()).unwrap();
    dir
}
/* REQ-060: unrelated persistence checks use an explicit ruleless workflow and active release. */
fn open_fixture(path: &Path) -> Result<IssueStore, StoreError> {
    let mut store = IssueStore::open(path)?;
    if store.all().unwrap().is_empty() {
        let mut workflow = default_workflow();
        for state in &mut workflow.states {
            state.rules.clear();
            state.release = false;
            if state.start {
                state.wip = false;
            }
        }
        store
            .save_workflow(0, workflow, &BTreeMap::new(), 0, &|_| true)
            .unwrap();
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
            &Context {
                exists: &|_| false,
                live: &|_| true,
            },
        )
        .unwrap();
        IssueStore::write(&store.db, &card, None).unwrap();
    }
    Ok(store)
}
fn new_issue(title: &str) -> NewIssue {
    NewIssue {
        title: title.into(),
        criteria: vec!["It works".into()],
        assigned: Some("mono-developer-1".into()),
        release: Some(Version::parse("1.0").unwrap()),
        ..NewIssue::default()
    }
}
fn counts(store: &IssueStore) -> (i64, i64, i64) {
    store
        .db()
        .query_row(
            "SELECT (SELECT count(*) FROM issues), (SELECT count(*) FROM history), (SELECT count(*) FROM issues_fts)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}
fn note(to: StateId, text: &str) -> Move {
    Move {
        to,
        note: text.into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}

/* REQ-043: AC-1, AC-7: numbers are per project from 1, max + 1, never
reused; issues and history read back unchanged after the store is opened
again, and the next number continues. */
#[test]
fn numbers_per_project_and_survives_reopening() {
    let (a, b) = (folder(), folder());
    let mut store_a = open_fixture(a.path()).unwrap();
    let mut store_b = open_fixture(b.path()).unwrap();
    assert_eq!(
        store_a
            .create(new_issue("One"), dev(), 1, &live)
            .unwrap()
            .number,
        1
    );
    assert_eq!(
        store_a
            .create(new_issue("Two"), dev(), 2, &live)
            .unwrap()
            .number,
        2
    );
    assert_eq!(
        store_b
            .create(new_issue("Other"), dev(), 3, &live)
            .unwrap()
            .number,
        1
    );
    store_a
        .move_issue(2, note(st(CLOSED), "dropped"), by(dev()), 4, None)
        .unwrap();
    assert_eq!(
        store_a
            .create(new_issue("Three"), dev(), 5, &live)
            .unwrap()
            .number,
        3
    );
    let before = store_a.all().unwrap();
    drop(store_a);
    let mut again = open_fixture(a.path()).unwrap();
    assert_eq!(again.all().unwrap(), before);
    assert_eq!(again.get(2).unwrap().history.len(), 2);
    assert_eq!(
        again
            .create(new_issue("Four"), dev(), 6, &live)
            .unwrap()
            .number,
        4
    );
}

/* REQ-043: AC-4, AC-9: no call updates or deletes a history row (the
triggers refuse it), and a refused change appends nothing. */
#[test]
fn history_is_append_only() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    store.create(new_issue("One"), dev(), 1, &live).unwrap();
    for statement in ["UPDATE history SET note = 'x'", "DELETE FROM history"] {
        let refused = store.db().execute(statement, []).unwrap_err().to_string();
        assert!(refused.contains("history is append-only"), "{refused}");
    }
    let before = counts(&store);
    assert!(
        store
            .move_issue(1, note(st(QA), "skip"), by(dev()), 2, None)
            .is_err()
    );
    assert!(
        store
            .edit(
                1,
                Edit {
                    assigned: Some(Some("gone".into())),
                    ..Edit::default()
                },
                dev(),
                2,
                &live
            )
            .is_err()
    );
    assert_eq!(counts(&store), before);
    store
        .move_issue(1, note(st(IN_PROGRESS), "start"), by(dev()), 3, None)
        .unwrap();
    assert_eq!(counts(&store), (before.0, before.1 + 1, before.2));
}

/* REQ-043: AC-9: a change that fails before its COMMIT leaves no issue
row, no history row and no index entry. */
#[test]
fn a_fault_before_commit_leaves_nothing() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    store.create(new_issue("Kept"), dev(), 1, &live).unwrap();
    let before = counts(&store);
    store.fail_before_commit = true;
    assert!(
        store
            .create(new_issue("Lost quokka"), dev(), 2, &live)
            .is_err()
    );
    assert!(
        store
            .move_issue(1, note(st(IN_PROGRESS), "lost wombat"), by(dev()), 2, None)
            .is_err()
    );
    store.fail_before_commit = false;
    assert_eq!(counts(&store), before);
    assert!(
        store
            .search("quokka wombat", &Filter::default(), 20)
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.get(1).unwrap().state, st(DEFINED));
}

/* REQ-043: AC-9: while another connection holds the write lock for over
5 seconds, a move is refused as locked after 5 seconds by the clock (#87)
and the issue is unchanged. */
#[test]
fn a_held_lock_refuses_the_change() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    store.create(new_issue("One"), dev(), 1, &live).unwrap();
    let path = dir.path().join(FILE);
    let (locked, release) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
    let holder = std::thread::spawn(move || {
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE;").unwrap();
        locked.0.send(()).unwrap();
        release.1.recv().unwrap();
        other.execute_batch("ROLLBACK;").unwrap();
    });
    locked.1.recv().unwrap();
    let started = std::time::Instant::now();
    let refused = store
        .move_issue(1, note(st(IN_PROGRESS), "start"), by(dev()), 2, None)
        .unwrap_err();
    let waited = started.elapsed();
    assert!(waited >= std::time::Duration::from_millis(project_store::BUSY_MS - 100));
    // By the clock, also where sleeps run long (#87).
    assert!(
        waited < std::time::Duration::from_millis(project_store::BUSY_MS + 1000),
        "{waited:?}"
    );
    assert_eq!(
        refused.to_string(),
        "issues.db is locked; nothing was changed"
    );
    release.0.send(()).unwrap();
    holder.join().unwrap();
    let issue = store.get(1).unwrap();
    assert_eq!((issue.state, issue.history.len()), (st(DEFINED), 1));
}

/* REQ-043: AC-24: a page move with a stale version is refused and changes
nothing; the current version succeeds. */
#[test]
fn a_stale_version_is_a_conflict() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    store.create(new_issue("One"), dev(), 1, &live).unwrap();
    assert_eq!(
        store.move_issue(1, note(st(IN_PROGRESS), "go"), by(Who::User), 2, Some(0)),
        Err(Refusal::Conflict {
            number: 1,
            current: 1
        })
    );
    assert_eq!(store.get(1).unwrap().version(), 1);
    let moved = store
        .move_issue(1, note(st(IN_PROGRESS), "go"), by(Who::User), 2, Some(1))
        .unwrap();
    assert_eq!(moved.history.last().unwrap().who, Who::User);
}

/* REQ-043: AC-27..AC-32: search ranks a title hit above a notes hit, finds
words added by a create, an edit or a move note at once and no longer finds
a removed word, carries a snippet with [ ], treats operators as words, and
applies the filters. */
#[test]
fn searches_by_rank_and_finds_changes_at_once() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    let mut noted = new_issue("Board layout");
    noted.note = "the login page broke".into();
    store.create(noted, dev(), 1, &live).unwrap();
    store
        .create(new_issue("Login timeout"), dev(), 2, &live)
        .unwrap();
    let mut linked = new_issue("Search box");
    linked.requirements = vec!["REQ-043".into()];
    store.create(linked, dev(), 3, &live).unwrap();
    let numbers = |store: &IssueStore, text: &str, filter: &Filter| -> Vec<u32> {
        store
            .search(text, filter, 20)
            .unwrap()
            .iter()
            .map(|f| f.issue.number)
            .collect()
    };
    let all = Filter::default();
    assert_eq!(numbers(&store, "login", &all), [2, 1]);
    let found = store.search("timeout", &all, 20).unwrap();
    assert!(
        found[0].snippet.contains("[timeout]") || found[0].snippet.contains("[Timeout]"),
        "{}",
        found[0].snippet
    );
    assert_eq!(numbers(&store, "REQ 043", &all), [3]);

    store
        .edit(
            3,
            Edit {
                next_step: Some("wire the platypus".into()),
                ..Edit::default()
            },
            dev(),
            4,
            &live,
        )
        .unwrap();
    assert_eq!(numbers(&store, "platypus", &all), [3]);
    store
        .edit(
            3,
            Edit {
                next_step: Some("done".into()),
                ..Edit::default()
            },
            dev(),
            5,
            &live,
        )
        .unwrap();
    assert!(numbers(&store, "platypus", &all).is_empty());
    store
        .move_issue(
            2,
            note(st(IN_PROGRESS), "pangolin found"),
            by(dev()),
            6,
            None,
        )
        .unwrap();
    assert_eq!(numbers(&store, "pangolin", &all), [2]);

    for hostile in [
        "\"a\" OR (b*",
        "NEAR",
        "-x",
        "title:login",
        "'; DROP TABLE issues;--",
        "NOT login",
    ] {
        assert!(store.search(hostile, &all, 20).is_ok(), "{hostile}");
    }
    assert_eq!(numbers(&store, "NOT login", &all), [2, 1]);
    assert_eq!(
        store
            .all()
            .unwrap()
            .iter()
            .filter(|issue| issue.kind == Kind::Issue)
            .count(),
        3
    );

    assert_eq!(
        numbers(
            &store,
            "login",
            &Filter {
                state: Some(st(IN_PROGRESS)),
                ..all.clone()
            }
        ),
        [2]
    );
    store
        .move_issue(1, note(st(CLOSED), "done"), by(dev()), 7, None)
        .unwrap();
    assert_eq!(numbers(&store, "login", &all), [2]);
    assert_eq!(
        numbers(
            &store,
            "login",
            &Filter {
                include_closed: true,
                ..all.clone()
            }
        ),
        [2, 1]
    );
    assert_eq!(
        store
            .search(
                "login",
                &Filter {
                    include_closed: true,
                    ..all
                },
                1
            )
            .unwrap()
            .len(),
        1
    );
}

/* REQ-043: the review and release checks run in the store as in the
domain: a release needs result PASS, evidence and a commit. */
#[test]
fn moves_through_the_store_follow_the_checks() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    store.create(new_issue("One"), dev(), 1, &live).unwrap();
    store
        .move_issue(1, note(st(IN_PROGRESS), "start"), by(dev()), 2, None)
        .unwrap();
    store
        .move_issue(1, note(st(REVIEW), "diff ready"), by(dev()), 3, None)
        .unwrap();
    let reviewer = Who::User;
    let pass = |to, evidence: &str, commit: &str| Move {
        to,
        note: "ok".into(),
        result: Some(Verdict::Pass),
        evidence: evidence.into(),
        commit: commit.into(),
    };
    store
        .move_issue(
            1,
            pass(st(QA), "read it", ""),
            by(reviewer.clone()),
            4,
            None,
        )
        .unwrap();
    let refused = store
        .move_issue(
            1,
            pass(st(RELEASED), "12 passed", ""),
            by(reviewer.clone()),
            5,
            None,
        )
        .unwrap_err();
    assert!(refused.to_string().ends_with("needs commit"), "{refused}");
    let released = store
        .move_issue(
            1,
            pass(st(RELEASED), "12 passed", "abc123"),
            by(reviewer),
            6,
            None,
        )
        .unwrap();
    let entry = released.history.last().unwrap();
    assert_eq!(
        (entry.result, entry.commit.as_str()),
        (Some(Verdict::Pass), "abc123")
    );
    assert_eq!(store.get(1).unwrap(), released);
}

/// Owner-only, as the data folder is.
#[cfg(unix)]
fn fs_set(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/* REQ-043: AC-27: on a fixed corpus each query returns the expected
numbers in the expected order: a title match (weight 10) above criteria
(4), requirement ids (3), next step and blocker (2) and notes (1); more
matching words, or a rarer word, rank higher; ties by number. */
#[test]
fn ranks_a_fixed_corpus() {
    let dir = folder();
    let mut store = open_fixture(dir.path()).unwrap();
    let issue =
        |title: &str, criteria: &[&str], next: &str, blocker: &str, reqs: &[&str], note: &str| {
            NewIssue {
                title: title.into(),
                criteria: criteria.iter().map(|c| (*c).to_owned()).collect(),
                next_step: next.into(),
                blocker: blocker.into(),
                requirements: reqs.iter().map(|r| (*r).to_owned()).collect(),
                note: note.into(),
                ..NewIssue::default()
            }
        };
    for new in [
        issue(
            "Invoice export fails",
            &["Rows are complete"],
            "",
            "",
            &[],
            "seen by the vendor",
        ),
        issue(
            "Totals rounding",
            &["The invoice total is shown"],
            "",
            "",
            &["REQ-043"],
            "",
        ),
        issue(
            "Settings page",
            &["Saves"],
            "",
            "",
            &[],
            "the invoice screen looked odd",
        ),
        issue("PDF export", &["Fits one page"], "", "", &[], ""),
        issue(
            "PDF preview",
            &["Opens fast"],
            "",
            "vendor contract pending",
            &[],
            "",
        ),
        issue(
            "Audit trail",
            &["Lists every change"],
            "check the log",
            "",
            &["REQ-044"],
            "export later",
        ),
    ] {
        store.create(new, dev(), 1, &live).unwrap();
    }
    let order = |text: &str| -> Vec<u32> {
        store
            .search(text, &Filter::default(), 20)
            .unwrap()
            .iter()
            .map(|f| f.issue.number)
            .collect()
    };
    // Title (10), then criteria (4), then notes (1).
    assert_eq!(order("invoice"), [1, 2, 3]);
    // Both words in a title first; pdf (2 issues) is rarer than export (3),
    // so its title match ranks above export's; a notes match last.
    assert_eq!(order("pdf export"), [4, 5, 1, 6]);
    // Both id words beat one.
    assert_eq!(order("REQ 044"), [6, 2]);
    // A blocker (2) above notes (1).
    assert_eq!(order("vendor"), [5, 1]);
}
