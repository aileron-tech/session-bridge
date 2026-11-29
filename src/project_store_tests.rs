use super::*;
use proptest::prelude::*;
use std::cell::Cell;
use std::fs;

fn data() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    fs_set(dir.path());
    platform::ensure_private_dir(dir.path()).unwrap();
    dir
}
/// An absolute folder of this platform: Windows needs a drive.
fn abs(path: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:{path}"))
    } else {
        PathBuf::from(path)
    }
}
fn hash_of(path: &Path) -> Vec<u8> {
    Sha256::digest(fs::read(path).unwrap()).to_vec()
}

/* REQ-043: AC-9a: the project id is <slug>-<16 hex> over the folder as
REQ-040 spells it: separators and . parts do not change it, another folder
with the same name gets the same slug and another hash, a long name is cut
to 32, a name without a-z0-9 gives "project". */
#[test]
fn names_projects_by_slug_and_folder_hash() {
    let id = project_id(&abs("/a/My App")).unwrap();
    let (slug_part, hash) = id.rsplit_once('-').unwrap();
    assert_eq!(slug_part, "my-app");
    assert_eq!(hash.len(), 16);
    assert!(hash.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(project_id(&abs("/a/My App/")).unwrap(), id);
    assert_eq!(project_id(&abs("/a/./My App")).unwrap(), id);
    assert_eq!(project_id(&abs("//a//My App")).unwrap(), id);
    let other = project_id(&abs("/b/My App")).unwrap();
    assert_ne!(other, id);
    assert!(other.starts_with("my-app-"));
    let long = format!("/w/{}", "abcdefghij".repeat(4));
    assert_eq!(slug(Path::new(&long)), "abcdefghij".repeat(4)[..32]);
    assert!(
        project_id(&abs("/w/...!!!"))
            .unwrap()
            .starts_with("project-")
    );
    assert_eq!(slug(Path::new("/w/__Session  Bridge__")), "session-bridge");
    assert_eq!(
        project_id(Path::new("relative/dir")),
        Err(StoreError::Folder)
    );
    assert_eq!(project_id(&abs("/a/../b")), Err(StoreError::Folder));
}

/* REQ-043: AC-9a: a symbolic link to a project folder is another project
(links are not resolved, REQ-014). */
#[cfg(unix)]
#[test]
fn a_link_to_a_folder_is_another_project() {
    let base = tempfile::tempdir().unwrap();
    let real = base.path().join("app");
    fs::create_dir(&real).unwrap();
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_ne!(project_id(&real).unwrap(), project_id(&link).unwrap());
}

/* REQ-043: AC-8, AC-9b: the id folder is 0700 with project.json naming the
folder; a marker naming another folder refuses with the collision and
writes nothing. */
#[test]
fn writes_the_marker_once_and_refuses_a_collision() {
    let data = data();
    let folder = &abs("/work/mono/");
    let dir = project_dir(data.path(), folder).unwrap();
    assert_eq!(dir, data.path().join(project_id(folder).unwrap()));
    let marker: Marker = crate::store::read_json(&dir.join(MARKER)).unwrap();
    assert_eq!(marker.folder, abs("/work/mono"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(dir.join(MARKER)).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(project_dir(data.path(), folder).unwrap(), dir);
    assert_eq!(
        known_projects(data.path()),
        [(project_id(folder).unwrap(), abs("/work/mono"))]
    );

    crate::store::write_json(
        &dir.join(MARKER),
        &Marker {
            folder: "/elsewhere".into(),
        },
    )
    .unwrap();
    let before = hash_of(&dir.join(MARKER));
    let entries = fs::read_dir(&dir).unwrap().count();
    assert_eq!(
        project_dir(data.path(), folder).unwrap_err().to_string(),
        format!(
            "project id collision: {} belongs to /elsewhere",
            project_id(folder).unwrap()
        )
    );
    assert_eq!(hash_of(&dir.join(MARKER)), before);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), entries);
}

const V1: &str = "CREATE TABLE t (x INTEGER);";
const V2: &str = "ALTER TABLE t ADD COLUMN y INTEGER;";

/* REQ-043: AC-8: a new database and its journal files are owner-only. */
#[cfg(unix)]
#[test]
fn creates_the_database_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let data = data();
    let path = data.path().join("issues.db");
    let db = open_db(&path, &[V1]).unwrap();
    db.execute("INSERT INTO t (x) VALUES (1)", []).unwrap();
    for name in ["issues.db", "issues.db-wal", "issues.db-shm"] {
        let mode = fs::metadata(data.path().join(name))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{name}");
    }
}

/* REQ-043: AC-9: an older schema is migrated once in one transaction; a
newer one is refused and left unchanged; a file that is not a database is
refused with "issues.db: <error>" and keeps its bytes. */
#[test]
fn migrates_older_and_refuses_newer_or_unreadable_files() {
    let data = data();
    let path = data.path().join("issues.db");
    {
        let db = open_db(&path, &[V1]).unwrap();
        db.execute("INSERT INTO t (x) VALUES (7)", []).unwrap();
    }
    {
        let db = open_db(&path, &[V1, V2]).unwrap();
        let (x, version): (i64, i64) = db
            .query_row(
                "SELECT x, (SELECT user_version FROM pragma_user_version) FROM t",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((x, version), (7, 2));
        db.execute("UPDATE t SET y = 1", []).unwrap();
    }
    // Opening again migrates nothing (V2 would fail on a second run).
    open_db(&path, &[V1, V2]).unwrap();

    {
        let db = open_db(&path, &[V1, V2]).unwrap();
        db.execute_batch("PRAGMA user_version = 99; PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let before = hash_of(&path);
    assert_eq!(
        open_db(&path, &[V1, V2]).unwrap_err().to_string(),
        "issues.db schema 99 is newer than this bridge"
    );
    assert_eq!(hash_of(&path), before);

    let garbage = data.path().join("other").join("issues.db");
    fs::create_dir_all(garbage.parent().unwrap()).unwrap();
    fs::write(
        &garbage,
        b"this is not a database, only some bytes that go on long enough",
    )
    .unwrap();
    let before = hash_of(&garbage);
    let refused = open_db(&garbage, &[V1]).unwrap_err().to_string();
    assert!(refused.starts_with("issues.db: "), "{refused}");
    assert_eq!(hash_of(&garbage), before);
    assert!(!garbage.with_file_name("issues.db-wal").exists());
    // Another project's store still opens.
    open_db(&data.path().join("fine.db"), &[V1]).unwrap();
}

/* REQ-043: AC-9: a failing migration leaves the schema as it was. */
#[test]
fn a_failed_migration_changes_nothing() {
    let data = data();
    let path = data.path().join("issues.db");
    open_db(&path, &[V1]).unwrap();
    assert!(open_db(&path, &[V1, "ALTER TABLE t ADD COLUMN y INTEGER; NOT SQL;"]).is_err());
    let db = open_db(&path, &[V1]).unwrap();
    let columns: i64 = db
        .query_row("SELECT count(*) FROM pragma_table_info('t')", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(columns, 1);
}

/* REQ-043: Locked: a lock wait keeps SQLite's retry delays (1, 2, 5 ... 100
ms), is cut to the time left, and ends once BUSY_MS has passed. */
#[test]
fn a_lock_wait_follows_the_delays_and_ends_at_the_budget() {
    let budget = Duration::from_millis(BUSY_MS);
    let ms = Duration::from_millis;
    assert_eq!(next_wait(0, Duration::ZERO, budget), Some(ms(1)));
    assert_eq!(next_wait(2, ms(3), budget), Some(ms(5)));
    assert_eq!(next_wait(11, ms(300), budget), Some(ms(100)));
    assert_eq!(next_wait(400, ms(4_000), budget), Some(ms(100)));
    assert_eq!(next_wait(400, ms(4_970), budget), Some(ms(30)));
    assert_eq!(next_wait(400, budget, budget), None);
    assert_eq!(next_wait(3, ms(9_000), budget), None);
}

/// Drives the busy handler through one locking event, from count 0, with
/// a clock that every sleep moves `factor` times the sleep asked for;
/// returns how long the event lasted on that clock.
fn one_locking_event(clock: &Cell<Instant>, started: &mut Instant, factor: f64) -> Duration {
    let begin = clock.get();
    let now = || clock.get();
    let sleep = |delay: Duration| clock.set(clock.get() + delay.mul_f64(factor));
    let mut count = 0;
    while wait_with(count, started, Duration::from_millis(BUSY_MS), &now, &sleep) {
        count += 1;
        assert!(count < 100_000, "the wait never ends");
    }
    clock.get() - begin
}

proptest! {
    /* REQ-043: Locked (#87): when sleeps run long (1x to 3x what was asked,
    a loaded CI runner ran about 2x), the busy handler still reports the
    lock by the clock: never before BUSY_MS, and at most one capped delay
    after it. */
    #[test]
    fn a_lock_wait_ends_by_the_clock_when_sleeps_run_long(factor in 1.0f64..3.0) {
        let clock = Cell::new(Instant::now());
        let mut started = clock.get();
        let lasted = one_locking_event(&clock, &mut started, factor);
        let budget = Duration::from_millis(BUSY_MS);
        prop_assert!(lasted >= budget, "{lasted:?}");
        prop_assert!(lasted <= budget + Duration::from_millis(100).mul_f64(factor), "{lasted:?}");
    }
}

/* REQ-043: Locked (#87): each locking event (count 0 again) gets the whole
budget, never what is left of an earlier one, however long ago it ended. */
#[test]
fn each_locking_event_waits_the_whole_budget() {
    let clock = Cell::new(Instant::now());
    let mut started = clock.get();
    let budget = Duration::from_millis(BUSY_MS);
    let first = one_locking_event(&clock, &mut started, 2.0);
    assert!(first >= budget, "{first:?}");
    // Right after the first event ended, and an hour later.
    let second = one_locking_event(&clock, &mut started, 2.0);
    assert!(second >= budget, "{second:?}");
    clock.set(clock.get() + Duration::from_secs(3600));
    let third = one_locking_event(&clock, &mut started, 1.0);
    assert!(
        (budget..=budget + Duration::from_millis(100)).contains(&third),
        "{third:?}"
    );
}

/* REQ-043: Locked (#87): issues.db and requirements.db, both opened through
open_db, carry the clock-bounded handler (SQLite reports busy_timeout 0 once
a handler of its own replaces the timeout), and a held lock is reported
after BUSY_MS of wall-clock time. */
#[test]
fn both_stores_report_a_held_lock_by_the_clock() {
    let data = data();
    for name in ["issues.db", "requirements.db"] {
        let path = data.path().join(name);
        let db = open_db(&path, &[V1]).unwrap();
        let timeout: i64 = db
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(timeout, 0, "{name}");
        let holder = Connection::open(&path).unwrap();
        holder.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let started = Instant::now();
        let refused = db.execute_batch("BEGIN IMMEDIATE;").unwrap_err();
        let waited = started.elapsed();
        holder.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(
            refused.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy),
            "{name}: {refused}"
        );
        assert!(
            waited >= Duration::from_millis(BUSY_MS - 100),
            "{name}: {waited:?}"
        );
        assert!(
            waited < Duration::from_millis(BUSY_MS + 1000),
            "{name}: {waited:?}"
        );
    }
}

/// Owner-only, as the data folder is.
#[cfg(unix)]
fn fs_set(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}
