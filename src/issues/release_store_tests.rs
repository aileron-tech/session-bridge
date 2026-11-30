use super::*;
use crate::workflow::states::*;

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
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
/* REQ-060: release persistence tests use a custom ruleless workflow without relaxing the production default. */
fn open_fixture(path: &Path) -> IssueStore {
    let mut store = IssueStore::open(path).unwrap();
    let saved = store.saved_workflow().unwrap();
    if saved.default {
        let mut workflow = default_workflow();
        for state in &mut workflow.states {
            state.rules.clear();
        }
        store
            .save_workflow(saved.version, workflow, &BTreeMap::new(), 0, &|_| true)
            .unwrap();
    }
    store
}

fn roster() -> Roster {
    Roster::new([
        ("mono-developer-1".into(), Some("developer".into())),
        ("mono-developer-2".into(), Some("developer".into())),
    ])
}
fn issue(title: &str, release: Option<&str>) -> NewIssue {
    NewIssue {
        title: title.into(),
        criteria: vec!["It works".into()],
        assigned: release.map(|_| "mono-developer-1".into()),
        release: release.map(v),
        ..NewIssue::default()
    }
}
fn release(version: &str) -> NewIssue {
    NewIssue {
        title: format!("Release {version}"),
        kind: Kind::Release,
        version: Some(v(version)),
        note: "planned".into(),
        ..NewIssue::default()
    }
}
fn to(state: &str, result: Option<Verdict>) -> Move {
    Move {
        to: st(state),
        note: format!("to {state}"),
        result,
        evidence: "ran the suite".into(),
        commit: "abc123".into(),
    }
}
/// The user moves issue `number` along `states`.
fn walk(store: &mut IssueStore, number: u32, states: &[(&str, Option<Verdict>)]) -> Issue {
    let mut issue = store.get(number).unwrap();
    for (state, result) in states {
        issue = store
            .user_move_in(
                number,
                to(state, *result),
                2,
                issue.version(),
                &fields::Assignees::default(),
                &roster(),
            )
            .unwrap();
    }
    issue
}
/// A planning release 1.0 (#1) with issue #2 linked and in qa.
fn project(store: &mut IssueStore) {
    let roster = roster();
    store
        .create_in(release("1.0"), Who::User, 1, &roster)
        .unwrap();
    store
        .create_in(issue("Ship it", Some("1.0")), Who::User, 1, &roster)
        .unwrap();
    walk(
        store,
        2,
        &[
            (IN_PROGRESS, None),
            (REVIEW, None),
            (QA, Some(Verdict::Pass)),
        ],
    );
}

/* REQ-052: AC-11: a v2 issues.db is migrated once, each issue becoming
kind `issue` with no version and no link and otherwise unchanged; kind,
version and link survive reopening. */
#[test]
fn kind_version_and_link_survive_and_migrate() {
    let dir = folder();
    {
        let mut db =
            project_store::open_db(&dir.path().join(FILE), &[SCHEMA_V1, SCHEMA_V2]).unwrap();
        // REQ-059: seed the historical schema without invoking current delivery creation.
        let roster = roster();
        let context = fields::Context {
            exists: &|_| false,
            live: &|name| roster.is_live(name),
        };
        let mut historical = fields::create(
            1,
            issue("Before releases", None),
            &st(DEFINED),
            Who::User,
            1,
            &context,
        )
        .unwrap();
        historical.owner = Some("mono-developer-1".into());
        historical.assigned = None;
        let tx = db.transaction().unwrap();
        IssueStore::write_legacy(&tx, &historical, None).unwrap();
        tx.commit().unwrap();
    }
    let mut store = open_fixture(dir.path());
    let migrated = store.get(1).unwrap();
    assert_eq!(
        (
            migrated.kind,
            migrated.version.clone(),
            migrated.release.clone()
        ),
        (Kind::Issue, None, None)
    );
    assert_eq!(migrated.title, "Before releases");
    assert_eq!(
        migrated.assigned, None,
        "unresolved legacy name never becomes a current identity"
    );
    assert_eq!(
        migrated.owner.as_deref(),
        Some("mono-developer-1"),
        "legacy provenance is preserved"
    );
    let roster = roster();
    store
        .create_in(release("1.0"), Who::User, 2, &roster)
        .unwrap();
    store
        .create_in(issue("Linked", Some("1.0")), Who::User, 2, &roster)
        .unwrap();
    drop(store);
    let store = open_fixture(dir.path());
    let card = store.get(2).unwrap();
    assert_eq!(
        (card.kind, card.version, card.state),
        (Kind::Release, Some(v("1.0")), ReleaseState::Planning.id())
    );
    assert_eq!(store.get(3).unwrap().release, Some(v("1.0")));
    assert_eq!(store.get(1).unwrap(), migrated);
    // A version is unique among release cards.
    let mut store = store;
    assert!(
        store
            .create_in(release("1.0"), Who::User, 3, &roster)
            .unwrap_err()
            .to_string()
            .contains("a release 1.0 exists")
    );
}

/* REQ-052: AC-12: a fault during publish or close leaves the card and
every linked issue unchanged; without it, publish moves them together. */
#[test]
fn a_fault_during_publish_or_close_changes_nothing() {
    let dir = folder();
    let mut store = open_fixture(dir.path());
    project(&mut store);
    let freeze = to("frozen", None);
    let card = store.get(1).unwrap();
    let card = store
        .user_move_in(
            1,
            freeze,
            3,
            card.version(),
            &fields::Assignees::default(),
            &roster(),
        )
        .unwrap();
    let linked = store.get(2).unwrap();
    for (state, result) in [("released", Some(Verdict::Pass)), ("closed", None)] {
        store.fail_before_commit = true;
        assert!(
            store
                .user_move_in(
                    1,
                    to(state, result),
                    4,
                    card.version(),
                    &fields::Assignees::default(),
                    &roster(),
                )
                .is_err()
        );
        store.fail_before_commit = false;
        assert_eq!(store.get(1).unwrap(), card, "{state}");
        assert_eq!(store.get(2).unwrap(), linked, "{state}");
    }
    let published = store
        .user_move_in(
            1,
            to("released", Some(Verdict::Pass)),
            4,
            card.version(),
            &fields::Assignees::default(),
            &roster(),
        )
        .unwrap();
    assert_eq!(published.state, ReleaseState::Released.id());
    let shipped = store.get(2).unwrap();
    assert_eq!(shipped.state, st(RELEASED));
    assert_eq!(shipped.history.len(), linked.history.len() + 1);
}

/* REQ-052: AC-8a (D-10): an issue of a released release that moves out of
the release state is written with the card's "#N reopened" entry in one
change: a fault leaves both unchanged; the card stays released. */
#[test]
fn a_reopen_writes_the_issue_and_the_card_together() {
    let dir = folder();
    let mut store = open_fixture(dir.path());
    project(&mut store);
    let none = fields::Assignees::default();
    let card = store.get(1).unwrap();
    let card = store
        .user_move_in(1, to("frozen", None), 3, card.version(), &none, &roster())
        .unwrap();
    let card = store
        .user_move_in(
            1,
            to("released", Some(Verdict::Pass)),
            4,
            card.version(),
            &none,
            &roster(),
        )
        .unwrap();
    let shipped = store.get(2).unwrap();
    assert_eq!(shipped.state, st(RELEASED));
    let back = to(FIX, Some(Verdict::NotPass));
    store.fail_before_commit = true;
    assert!(
        store
            .user_move_in(2, back.clone(), 5, shipped.version(), &none, &roster())
            .is_err()
    );
    store.fail_before_commit = false;
    assert_eq!(store.get(1).unwrap(), card);
    assert_eq!(store.get(2).unwrap(), shipped);
    let reopened = store
        .user_move_in(2, back, 5, shipped.version(), &none, &roster())
        .unwrap();
    assert_eq!(reopened.state, st(FIX));
    let card = store.get(1).unwrap();
    assert_eq!(card.state, ReleaseState::Released.id());
    assert_eq!(card.history.last().unwrap().note, "#2 reopened: to fix");
}

/* REQ-052: AC-5, AC-6 (store): a frozen release bars other issues from the
release state; leaving it needs a note and a manager, and the note is in
both histories; a release card is not counted in the workflow's states. */
#[test]
fn the_store_keeps_the_barrier_and_both_histories() {
    let dir = folder();
    let mut store = open_fixture(dir.path());
    project(&mut store);
    let roster = roster();
    let mut other = issue("Not in it", Some("1.0"));
    other.assigned = Some("mono-developer-2".into());
    store.create_in(other, Who::User, 2, &roster).unwrap();
    walk(
        &mut store,
        3,
        &[
            (IN_PROGRESS, None),
            (REVIEW, None),
            (QA, Some(Verdict::Pass)),
        ],
    );
    // Leave the planning release as unassigned queued work, preserving the
    // foreign frozen-release barrier independently of assignment requirements.
    store
        .edit_in(
            3,
            Edit {
                assigned: Some(None),
                release: Some(None),
                note: "Queue outside this release".into(),
                ..Edit::default()
            },
            Who::User,
            2,
            &roster,
        )
        .unwrap();
    let card = store.get(1).unwrap();
    store
        .user_move_in(
            1,
            to("frozen", None),
            3,
            card.version(),
            &fields::Assignees::default(),
            &roster,
        )
        .unwrap();
    let other = store.get(3).unwrap();
    let barred = store
        .user_move_in(
            3,
            to(RELEASED, Some(Verdict::Pass)),
            4,
            other.version(),
            &fields::Assignees::default(),
            &roster,
        )
        .unwrap_err();
    assert!(
        barred
            .to_string()
            .contains("waits for the next release (#1 1.0 is frozen)"),
        "{barred}"
    );

    // Keep the release authorization check independent of assignment: an
    // unassigned participant still cannot leave a frozen release as a developer.
    store
        .edit_in(
            2,
            Edit {
                assigned: Some(None),
                note: "Return participant to queue".into(),
                ..Edit::default()
            },
            Who::User,
            4,
            &roster,
        )
        .unwrap();
    // A developer session cannot take #2 out of the frozen release.
    let leave = |note: &str| Edit {
        release: Some(None),
        note: note.into(),
        ..Edit::default()
    };
    let dev = Who::Session("mono-developer-1".into());
    assert!(
        store
            .edit_in(2, leave("not ready"), dev, 5, &roster)
            .unwrap_err()
            .to_string()
            .contains("needs a release manager")
    );
    assert!(
        store
            .edit_in(2, leave(""), Who::User, 5, &roster)
            .unwrap_err()
            .to_string()
            .contains("needs a note")
    );
    let left = store
        .edit_in(2, leave("not ready"), Who::User, 5, &roster)
        .unwrap();
    assert_eq!(left.release, None);
    let card = store.get(1).unwrap();
    assert_eq!(
        card.history.last().unwrap().note,
        "#2 left the release: not ready"
    );
    assert_eq!(left.history.last().unwrap().note, "not ready");

    // Workflow counts see issues only.
    let counts = store.state_counts().unwrap();
    assert_eq!(counts.get(&ReleaseState::Frozen.id()), None);
}
