//! Unix discovery: Codex through process-owned file handles and its metadata
//! database, Claude through its session records.
use super::{Session, Sources, is_alive, parse_codex_record, project_name};
use crate::domain::{Provider, SessionId};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    fs,
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    time::timeout,
};
use uuid::Uuid;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeRecord {
    pid: u32,
    session_id: Uuid,
    cwd: PathBuf,
    messaging_socket_path: Option<PathBuf>,
    name: Option<String>,
    status: Option<String>,
    /// What a `waiting` session waits for (REQ-042).
    waiting_for: Option<String>,
    kind: Option<String>,
    #[serde(default)]
    session_bridge: bool,
}
impl ClaudeRecord {
    /// The waiting label: only while Claude says the session is `waiting`
    /// (REQ-042). Pure.
    fn waiting(&self) -> Option<String> {
        (self.status.as_deref() == Some("waiting"))
            .then(|| self.waiting_for.as_deref().and_then(super::waiting_label))
            .flatten()
    }
}
#[derive(Deserialize)]
struct IndexEntry {
    id: Uuid,
    thread_name: String,
}

/// lsof lives in /usr/sbin on macOS and in /usr/bin on Linux distributions.
const LSOF: &str = if cfg!(target_os = "macos") {
    "/usr/sbin/lsof"
} else {
    "/usr/bin/lsof"
};

/// The state the Codex scan depends on: Codex processes (the executable, or
/// a script it runs such as `node .../codex.js`, is named codex...) and the
/// thread lock files. Cheap: one `ps`, one directory read.
pub(super) async fn codex_state(sources: &Sources) -> Result<super::CodexState> {
    let output = timeout(
        Duration::from_secs(5),
        Command::new("/bin/ps")
            .args(["-axo", "pid=,args="])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("ps timed out")??;
    let named_codex = |word: &str| {
        Path::new(word)
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("codex"))
    };
    let mut pids: Vec<u32> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            words.take(2).any(named_codex).then_some(pid)
        })
        .collect();
    pids.sort_unstable();
    let mut locks = Vec::new();
    match fs::read_dir(sources.codex_home.join("thread-writer-locks")).await {
        Ok(mut entries) => {
            while let Some(entry) = entries.next_entry().await? {
                if let Ok(meta) = entry.metadata().await {
                    locks.push((
                        entry.file_name().to_string_lossy().into_owned(),
                        meta.len(),
                        meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH),
                    ));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    locks.sort();
    Ok(super::CodexState { pids, locks })
}

pub(super) async fn discover_codex(sources: &Sources) -> Result<Vec<Session>> {
    let codex_home = match fs::canonicalize(&sources.codex_home).await {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let uid = unsafe { libc::geteuid() }.to_string();
    let output = timeout(
        Duration::from_secs(5),
        Command::new(LSOF)
            .args(["-nP", "-a", "-u", &uid, "-Fpn"])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Codex discovery timed out")??;
    anyhow::ensure!(
        output.status.success() || output.status.code() == Some(1),
        "lsof failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut pid = 0;
    let mut sessions = Vec::new();
    let mut locked_threads = BTreeMap::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(id) = line.strip_prefix('p') {
            pid = id.parse().context("Invalid lsof PID")?;
        }
        if let Some(path) = line.strip_prefix('n') {
            let path = Path::new(path);
            if path.parent() == Some(codex_home.join("thread-writer-locks").as_path())
                && path.extension().is_some_and(|ext| ext == "lock")
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
                && let Ok(id) = Uuid::parse_str(stem)
            {
                locked_threads.insert(id, pid);
            }
            if path.starts_with(codex_home.join("sessions"))
                && path.extension().is_some_and(|v| v == "jsonl")
            {
                let file = match fs::File::open(path).await {
                    Ok(file) => file,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e.into()),
                };
                let mut line = String::new();
                BufReader::new(file).read_line(&mut line).await?;
                match parse_codex_record(&line, pid) {
                    Ok(session) => sessions.push(session),
                    Err(e) => eprintln!(
                        "Ignoring unsupported Codex metadata {}: {e}",
                        path.display()
                    ),
                }
            }
        }
    }
    sessions.extend(discover_locked_codex(sources, &locked_threads).await?);
    let index = sources.codex_home.join("session_index.jsonl");
    match fs::File::open(&index).await {
        Ok(file) => {
            let mut names = BTreeMap::new();
            let mut lines = BufReader::new(file).lines();
            while let Some(line) = lines.next_line().await? {
                match serde_json::from_str::<IndexEntry>(&line) {
                    Ok(entry) => {
                        names.insert(entry.id.to_string(), entry.thread_name);
                    }
                    Err(e) => eprintln!("Ignoring malformed Codex session-index entry: {e}"),
                }
            }
            for session in &mut sessions {
                if let Some(id) = session.session_id.strip_prefix("codex:")
                    && let Some(name) = names.get(id)
                {
                    session.name.clone_from(name);
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(sessions)
}
#[derive(Deserialize)]
struct CodexThreadMetadata {
    id: Uuid,
    cwd: PathBuf,
    title: String,
    source: String,
    attached_thread_parent_id: Option<String>,
}

async fn discover_locked_codex(
    sources: &Sources,
    owners: &BTreeMap<Uuid, u32>,
) -> Result<Vec<Session>> {
    if owners.is_empty() {
        return Ok(Vec::new());
    }
    let mut entries = fs::read_dir(&sources.codex_home).await?;
    let mut database = None;
    while let Some(entry) = entries.next_entry().await? {
        let name = entry.file_name();
        let Some(version) = name
            .to_str()
            .and_then(|name| name.strip_prefix("state_"))
            .and_then(|name| name.strip_suffix(".sqlite"))
            .and_then(|version| version.parse::<u32>().ok())
        else {
            continue;
        };
        if database
            .as_ref()
            .is_none_or(|(current, _)| version > *current)
        {
            database = Some((version, entry.path()));
        }
    }
    let (_, database) = database.context("Live Codex threads have no metadata database")?;
    // Only parsed UUIDs enter SQL; the database is opened read-only.
    let ids = owners
        .keys()
        .map(|id| format!("'{id}'"))
        .collect::<Vec<_>>()
        .join(",");
    let query = format!(
        "SELECT id,cwd,title,source,attached_thread_parent_id FROM threads WHERE id IN ({ids})"
    );
    let stdout = query_metadata(&database, &query).await?;
    if stdout.is_empty() {
        return Ok(Vec::new());
    }
    let rows: Vec<CodexThreadMetadata> = serde_json::from_slice(&stdout)?;
    rows.into_iter().map(|row| {
        let source = if row.source.starts_with('{') {
            serde_json::from_str(&row.source)?
        } else { serde_json::Value::String(row.source) };
        let record = serde_json::json!({"type":"session_meta","payload":{"id":row.id,"cwd":row.cwd,"source":source}});
        let mut session = parse_codex_record(&record.to_string(), owners[&row.id])?;
            if row.attached_thread_parent_id.is_some() {
                session.kind = "subagent".into();
            }
        session.name = row.title;
        Ok(session)
    }).collect()
}

/// `file:` URI for an immutable read of `path`, with URI characters escaped.
fn immutable_uri(path: &Path) -> String {
    let mut escaped = String::new();
    for c in path.to_string_lossy().chars() {
        match c {
            '%' => escaped.push_str("%25"),
            '?' => escaped.push_str("%3f"),
            '#' => escaped.push_str("%23"),
            ' ' => escaped.push_str("%20"),
            c => escaped.push(c),
        }
    }
    format!("file:{escaped}?mode=ro&immutable=1")
}

async fn sqlite_json(database: &str, query: &str) -> Result<std::process::Output> {
    timeout(
        Duration::from_secs(5),
        Command::new("/usr/bin/sqlite3")
            .args(["-readonly", "-json", database, query])
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("Codex metadata query timed out")?
    .map_err(Into::into)
}

/// Runs a read-only query on Codex's database. Codex keeps it in WAL mode
/// and checkpoints the -wal and -shm files away from time to time; a
/// read-only open then cannot create the shared-memory file and fails. With
/// no -wal file every committed change is in the main file, so the query is
/// repeated as an immutable read.
pub(crate) async fn query_metadata(database: &Path, query: &str) -> Result<Vec<u8>> {
    let output = sqlite_json(&database.to_string_lossy(), query).await?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let mut wal = database.as_os_str().to_owned();
    wal.push("-wal");
    if !Path::new(&wal).exists() {
        let retry = sqlite_json(&immutable_uri(database), query).await?;
        if retry.status.success() {
            return Ok(retry.stdout);
        }
    }
    anyhow::bail!(
        "Codex metadata query failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

pub(super) async fn discover_claude(sources: &Sources) -> Result<Vec<Session>> {
    let mut entries = match fs::read_dir(sources.claude_home.join("sessions")).await {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut sessions = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        if entry.path().extension().is_none_or(|v| v != "json") {
            continue;
        }
        let raw = match fs::read_to_string(entry.path()).await {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let record: ClaudeRecord = match serde_json::from_str(&raw) {
            Ok(record) => record,
            Err(e) => {
                eprintln!(
                    "Ignoring unsupported Claude session record {}: {e}",
                    entry.path().display()
                );
                continue;
            }
        };
        if record.session_bridge || !is_alive(record.pid) {
            continue;
        }
        let waiting_for = record.waiting();
        if let Some(socket) = record.messaging_socket_path {
            if !socket.exists() {
                continue;
            }
            sessions.push(Session {
                session_id: SessionId {
                    provider: Provider::Claude,
                    id: record.session_id,
                }
                .to_string(),
                agent: Provider::Claude,
                project: project_name(&record.cwd),
                cwd: record.cwd,
                name: record.name.unwrap_or_else(|| record.session_id.to_string()),
                status: record.status.unwrap_or_else(|| "open".into()),
                kind: record.kind.unwrap_or_else(|| "session".into()),
                host: None,
                waiting_for,
                restart: None,
                pid: record.pid,
                socket: Some(socket),
            });
        }
    }
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-042: A Claude session waits for its record's waitingFor only
    while its status is waiting; the label is cleaned. */
    #[test]
    fn reads_what_a_claude_session_waits_for() {
        let record = |extra: &str| -> ClaudeRecord {
            serde_json::from_str(&format!(
                r#"{{"pid": 1, "sessionId": "{}", "cwd": "/w/mono"{extra}}}"#,
                Uuid::nil()
            ))
            .unwrap()
        };
        assert_eq!(
            record(r#", "status": "waiting", "waitingFor": "permission""#)
                .waiting()
                .as_deref(),
            Some("permission")
        );
        assert_eq!(
            record(r#", "status": "waiting", "waitingFor": " plan\napproval ""#)
                .waiting()
                .as_deref(),
            Some("plan approval")
        );
        assert_eq!(record(r#", "status": "waiting""#).waiting(), None);
        assert_eq!(
            record(r#", "status": "waiting", "waitingFor": "  ""#).waiting(),
            None
        );
        assert_eq!(
            record(r#", "status": "busy", "waitingFor": "permission""#).waiting(),
            None
        );
        assert_eq!(record("").waiting(), None);
    }

    /* REQ-015: Codex metadata is read while Codex has checkpointed its WAL
    away (no -wal or -shm file), when a read-only open cannot start. */
    #[tokio::test]
    async fn reads_a_checkpointed_wal_database() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("state_5.sqlite");
        let created = std::process::Command::new("/usr/bin/sqlite3")
            .arg(&database)
            .arg("pragma journal_mode=wal; create table threads(id text); insert into threads values('a'); pragma wal_checkpoint(truncate);")
            .output()
            .unwrap();
        assert!(created.status.success());
        // Apple's sqlite3 keeps its WAL on close; Codex's SQLite removes it.
        for side in ["state_5.sqlite-wal", "state_5.sqlite-shm"] {
            let _ = std::fs::remove_file(dir.path().join(side));
        }
        let plain = sqlite_json(&database.to_string_lossy(), "SELECT id FROM threads")
            .await
            .unwrap();
        assert!(
            !plain.status.success(),
            "the read-only open fails as in Codex's state"
        );
        let rows = query_metadata(&database, "SELECT id FROM threads")
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&rows).contains(r#""id":"a""#));
    }

    /* REQ-015: The immutable read names the database in a URI with its path escaped. */
    #[test]
    fn escapes_immutable_uris() {
        assert_eq!(
            immutable_uri(Path::new("/Users/a b/c?d#e%f.sqlite")),
            "file:/Users/a%20b/c%3fd%23e%25f.sqlite?mode=ro&immutable=1"
        );
    }
}
