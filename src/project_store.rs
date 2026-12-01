//! A project's own stores in the data folder (REQ-043, REQ-044):
//! `<data>/<project-id>/` holds `project.json` (the folder it belongs to)
//! and one SQLite database per kind (`issues.db`). The id and slug are
//! pure; the folder, marker and database opening are infrastructure.
use crate::platform;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use thiserror::Error;

/// Why a project's store cannot be used. Each refuses that project's calls
/// and leaves its files as they are.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StoreError {
    #[error("a project is named by its absolute folder, without .. parts")]
    Folder,
    #[error("project id collision: {id} belongs to {other}")]
    Collision { id: String, other: String },
    #[error("{file} schema {found} is newer than this bridge")]
    Newer { file: String, found: i64 },
    #[error("{file}: {reason}")]
    Unreadable { file: String, reason: String },
    #[error("{file} is locked; nothing was changed")]
    Locked { file: String },
}

/// A folder as REQ-040 spells it: absolute, without repeated or trailing
/// separators or `.` parts; `..` parts are refused. Links are not resolved.
pub fn spell(folder: &Path) -> Result<PathBuf, StoreError> {
    if !folder.is_absolute() || folder.components().any(|c| c == Component::ParentDir) {
        return Err(StoreError::Folder);
    }
    Ok(folder.components().collect())
}

/// The id folder's readable part: the last folder name lowercased, other
/// characters than `a-z0-9` as `-`, runs collapsed, trimmed, cut to 32;
/// `project` when nothing is left. Pure.
pub fn slug(folder: &Path) -> String {
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let collapsed = mapped
        .split('-')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let cut: String = collapsed.chars().take(32).collect();
    let cut = cut.trim_matches('-');
    if cut.is_empty() {
        "project".into()
    } else {
        cut.to_owned()
    }
}

/// The project id `<slug>-<16 hex>`: the hex is the start of SHA-256 over
/// the spelled folder's bytes. Pure.
pub fn project_id(folder: &Path) -> Result<String, StoreError> {
    let folder = spell(folder)?;
    let digest = Sha256::digest(folder.as_os_str().as_encoded_bytes());
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{}-{hex}", slug(&folder)))
}

/// `project.json`: which folder an id folder belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub folder: PathBuf,
}
pub const MARKER: &str = "project.json";

/// The id folder of `folder` in `data`, made owner-only, with its marker
/// written once. A marker naming another folder refuses and writes nothing.
pub fn project_dir(data: &Path, folder: &Path) -> Result<PathBuf, StoreError> {
    let folder = spell(folder)?;
    let id = project_id(&folder)?;
    let dir = data.join(&id);
    let marker = dir.join(MARKER);
    let unreadable = |reason: String| StoreError::Unreadable {
        file: MARKER.into(),
        reason,
    };
    if marker.exists() {
        let found: Marker =
            crate::store::read_json(&marker).map_err(|e| unreadable(format!("{e:#}")))?;
        if found.folder != folder {
            return Err(StoreError::Collision {
                id,
                other: found.folder.display().to_string(),
            });
        }
        return Ok(dir);
    }
    platform::ensure_private_dir(&dir).map_err(|e| unreadable(format!("{e:#}")))?;
    crate::store::write_json(&marker, &Marker { folder })
        .map_err(|e| unreadable(format!("{e:#}")))?;
    Ok(dir)
}

/// The id folders in `data` with their markers, for listing stores whose
/// folder is gone (AC-9c). Folders without a readable marker are skipped.
pub fn known_projects(data: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(data) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let marker: Marker = crate::store::read_json(&e.path().join(MARKER)).ok()?;
            let id = e.file_name().to_string_lossy().into_owned();
            (project_id(&marker.folder).ok()? == id).then_some((id, marker.folder))
        })
        .collect();
    found.sort();
    found
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}
/// A SQLite error as a store error: busy means locked.
pub fn sql_error(file: &str, e: &rusqlite::Error) -> StoreError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            StoreError::Locked { file: file.into() }
        }
        _ => StoreError::Unreadable {
            file: file.into(),
            reason: e.to_string(),
        },
    }
}

/// How long a change waits for another program's lock, by the clock.
pub const BUSY_MS: u64 = 5000;

/// SQLite's own retry delays in milliseconds; the last one repeats.
const BUSY_DELAYS_MS: [u64; 12] = [1, 2, 5, 10, 15, 20, 25, 25, 25, 50, 50, 100];

/// The sleep before retry `count` of a held lock, `waited` into the wait:
/// SQLite's delay, cut to what is left of `budget`; `None` once the budget
/// is spent. SQLite's own busy timeout adds up the sleeps it asked for and
/// reads no clock, so on a machine whose sleeps run long a 5 s wait took
/// up to 10 s (#87). Pure.
fn next_wait(count: usize, waited: Duration, budget: Duration) -> Option<Duration> {
    let left = budget.checked_sub(waited).filter(|left| !left.is_zero())?;
    let delay = BUSY_DELAYS_MS[count.min(BUSY_DELAYS_MS.len() - 1)];
    Some(Duration::from_millis(delay).min(left))
}

/// One call of the busy handler: retry `count` of a locking event that
/// began at `started` (count 0 starts a new one). Sleeps and asks SQLite
/// to retry while the budget lasts; `false` reports the lock.
fn wait_with(
    count: i32,
    started: &mut Instant,
    budget: Duration,
    now: &dyn Fn() -> Instant,
    sleep: &dyn Fn(Duration),
) -> bool {
    let at = now();
    if count <= 0 {
        *started = at;
    }
    let count = usize::try_from(count).unwrap_or(0);
    match next_wait(count, at.saturating_duration_since(*started), budget) {
        Some(delay) => {
            sleep(delay);
            true
        }
        None => false,
    }
}

/// The connection's busy handler: waits for a lock for `budget` of
/// wall-clock time (REQ-043 Locked).
fn wait_for_lock(budget: Duration) -> impl FnMut(i32) -> bool + Send + 'static {
    let mut started = Instant::now();
    move |count| {
        wait_with(
            count,
            &mut started,
            budget,
            &Instant::now,
            &std::thread::sleep,
        )
    }
}

/// Opens the database at `path` (REQ-043 Storage): created owner-only when
/// missing, checked (`quick_check`) before anything is written, then WAL
/// with synchronous writes; `migrations[i]` brings schema `i` to `i + 1`,
/// all missing ones in one transaction. A newer schema or an unreadable
/// file is refused and never written to.
pub fn open_db(path: &Path, migrations: &[&str]) -> Result<Connection, StoreError> {
    open_db_with(path, migrations, |_, _| Ok(()), |_, _| Ok(()))
}

/// Runs data conversion inside the same transaction as schema upgrades.
pub fn open_db_with(
    path: &Path,
    migrations: &[&str],
    before: impl FnOnce(&Connection, i64) -> Result<(), StoreError>,
    migrate: impl FnOnce(&Connection, i64) -> Result<(), StoreError>,
) -> Result<Connection, StoreError> {
    let file = file_name(path);
    let unreadable = |reason: String| StoreError::Unreadable {
        file: file.clone(),
        reason,
    };
    if !path.exists() {
        // The journal files take the database file's mode.
        platform::private_options()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| unreadable(e.to_string()))?;
    }
    let mut db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| sql_error(&file, &e))?;
    db.busy_handler(Some(wait_for_lock(Duration::from_millis(BUSY_MS))))
        .map_err(|e| sql_error(&file, &e))?;
    // Reads only, so a damaged file is refused before anything is written.
    let check: String = db
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|e| sql_error(&file, &e))?;
    if check != "ok" {
        return Err(unreadable(check));
    }
    let found: i64 = db
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| sql_error(&file, &e))?;
    let ours = i64::try_from(migrations.len()).unwrap_or(i64::MAX);
    if found > ours {
        return Err(StoreError::Newer { file, found });
    }
    db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")
        .map_err(|e| sql_error(&file, &e))?;
    if found < ours {
        before(&db, found)?;
        // Foreign keys are off while migrating, so a step may rebuild a
        // table others reference (SQLite's ALTER TABLE procedure); the
        // pragma cannot change inside a transaction. `foreign_key_check`
        // proves every reference before COMMIT.
        db.execute_batch("PRAGMA foreign_keys = OFF;")
            .map_err(|e| sql_error(&file, &e))?;
        let start = usize::try_from(found).unwrap_or(0);
        let mut batch = String::from("BEGIN IMMEDIATE;\n");
        for step in &migrations[start..] {
            batch.push_str(step);
            batch.push('\n');
        }
        batch.push_str(&format!("PRAGMA user_version = {ours};"));
        let migrated = db
            .execute_batch(&batch)
            .map_err(|e| sql_error(&file, &e))
            .and_then(|()| migrate(&db, found))
            .and_then(|()| {
                db.query_row("PRAGMA foreign_key_check", [], |row| {
                    row.get::<_, String>(0)
                })
                .optional()
                .map_err(|e| sql_error(&file, &e))
            })
            .and_then(|broken| match broken {
                Some(table) => Err(unreadable(format!(
                    "migration left a broken reference in {table}"
                ))),
                None => db
                    .execute_batch("COMMIT;")
                    .map_err(|e| sql_error(&file, &e)),
            });
        if let Err(e) = migrated {
            let _ = db.execute_batch("ROLLBACK;");
            return Err(e);
        }
    }
    db.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| sql_error(&file, &e))?;
    Ok(db)
}

#[cfg(test)]
#[path = "project_store_tests.rs"]
mod tests;
