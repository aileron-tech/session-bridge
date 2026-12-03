//! Unix discovery: Codex through process-owned file handles and its metadata
//! database, Claude through its session records.
use super::{Session, Sources, is_alive, parse_codex_record, project_name};
use crate::domain::{Provider, SessionId};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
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
/// Reads a Claude session record from its first complete JSON value, which
/// must be an object, and returns it with the count of bytes after it that
/// were ignored (0 when only whitespace follows). A shorter rewrite of a
/// record can leave the tail of an earlier version behind it (REQ-053). Pure.
fn read_claude_record(raw: &[u8]) -> Result<(ClaudeRecord, usize), serde_json::Error> {
    use serde::de::Error as _;
    match raw.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{') => {}
        Some(_) => return Err(serde_json::Error::custom("not a JSON object")),
        None => return Err(serde_json::Error::custom("empty record")),
    }
    let mut values = serde_json::Deserializer::from_slice(raw).into_iter::<ClaudeRecord>();
    let record = values
        .next()
        .unwrap_or_else(|| Err(serde_json::Error::custom("empty record")))?;
    let rest = &raw[values.byte_offset()..];
    let trailing = if rest.iter().all(u8::is_ascii_whitespace) {
        0
    } else {
        rest.len()
    };
    Ok((record, trailing))
}

/// The damaged Claude session records already reported, by path and a hash
/// of the content reported, so each is logged once per process until it
/// changes (REQ-053).
#[derive(Debug, Default)]
struct RecordReports(HashMap<PathBuf, u64>);
impl RecordReports {
    /// Whether this content of the record at `path` is reported for the
    /// first time; remembers it.
    fn first(&mut self, path: &Path, raw: &[u8]) -> bool {
        let mut hasher = DefaultHasher::new();
        raw.hash(&mut hasher);
        let content = hasher.finish();
        self.0.insert(path.to_path_buf(), content) != Some(content)
    }
    /// Forgets a record that reads clean again.
    fn clear(&mut self, path: &Path) {
        self.0.remove(path);
    }
    /// Forgets the records no longer present.
    fn keep_only(&mut self, present: &[PathBuf]) {
        self.0.retain(|path, _| present.contains(path));
    }
}
static RECORD_REPORTS: LazyLock<Mutex<RecordReports>> = LazyLock::new(Mutex::default);

/// What reading a record leaves to log, if anything: a warning for a tail
/// after its first value, or why it was ignored (REQ-053). Pure.
fn record_report(
    path: &Path,
    read: &Result<(ClaudeRecord, usize), serde_json::Error>,
) -> Option<String> {
    match read {
        Ok((_, 0)) => None,
        Ok((_, trailing)) => Some(format!(
            "Warning: ignoring {trailing} trailing bytes in Claude session record {}",
            path.display()
        )),
        Err(e) => Some(format!(
            "Ignoring unsupported Claude session record {}: {e}",
            path.display()
        )),
    }
}

/// Reads one record file and logs, once per content, what was ignored.
fn read_claude_record_at(path: &Path, raw: &[u8]) -> Option<ClaudeRecord> {
    let read = read_claude_record(raw);
    let report = record_report(path, &read);
    let mut reports = RECORD_REPORTS.lock().unwrap_or_else(|e| e.into_inner());
    match report {
        None => reports.clear(path),
        Some(line) => {
            if reports.first(path, raw) {
                eprintln!("{line}");
            }
        }
    }
    read.ok().map(|(record, _)| record)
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

/// The lsof arguments that list the open files of the Codex processes
/// `pids` only (REQ-015 A-1 D-4); None when there is none to read. Pure.
pub(super) fn lsof_args(pids: &[u32]) -> Option<Vec<String>> {
    if pids.is_empty() {
        return None;
    }
    let list = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    Some(
        ["-nP", "-a", "-p", list.as_str(), "-Fpn"]
            .map(str::to_owned)
            .to_vec(),
    )
}

/// The Codex sessions held open by the Codex processes `pids`, from
/// [`codex_state`].
pub(super) async fn discover_codex(sources: &Sources, pids: &[u32]) -> Result<Vec<Session>> {
    let codex_home = match fs::canonicalize(&sources.codex_home).await {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let Some(args) = lsof_args(pids) else {
        return Ok(Vec::new());
    };
    let output = timeout(
        Duration::from_secs(5),
        Command::new(LSOF).args(&args).kill_on_drop(true).output(),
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
    let mut present = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        if path.extension().is_none_or(|v| v != "json") {
            continue;
        }
        // Bytes, not a string: invalid UTF-8 in a tail must not fail the read.
        let raw = match fs::read(&path).await {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let record = read_claude_record_at(&path, &raw);
        present.push(path);
        let Some(record) = record else {
            continue;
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
                working_on: None,
                no_issue: false,
                pid: record.pid,
                client_pid: None,
                socket: Some(socket),
            });
        }
    }
    RECORD_REPORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keep_only(&present);
    Ok(sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-015: A-1 AC-3: lsof reads only the Codex processes' files: with
    no Codex process it does not run, otherwise it names exactly their
    pids. */
    #[test]
    fn lsof_reads_only_the_codex_processes() {
        assert_eq!(lsof_args(&[]), None);
        assert_eq!(
            lsof_args(&[7, 42]).unwrap(),
            ["-nP", "-a", "-p", "7,42", "-Fpn"]
        );
        assert_eq!(lsof_args(&[9]).unwrap(), ["-nP", "-a", "-p", "9", "-Fpn"]);
    }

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

    fn record_json(pid: u32, socket: &Path) -> String {
        format!(
            r#"{{"pid": {pid}, "sessionId": "{}", "cwd": "/w/mono", "messagingSocketPath": "{}"}}"#,
            Uuid::new_v4(),
            socket.display()
        )
    }

    /* REQ-053: AC-1: A complete record followed by a tail (a JSON fragment,
    a second object, garbage, NULs, non-UTF-8 bytes) yields exactly what its
    first value says; a whitespace-only tail counts as clean. */
    #[test]
    fn reads_a_record_from_its_first_json_value() {
        let id = Uuid::new_v4();
        let clean = format!(
            r#"{{"pid": 7, "sessionId": "{id}", "cwd": "/w/mono", "messagingSocketPath": "/s/in.sock", "name": "dev", "status": "busy", "kind": "interactive"}}"#
        );
        let tails: [&[u8]; 7] = [
            b"",
            b" \n\t",
            b"}",
            b", \"name\": \"other\"}",
            br#"{"pid": 8, "sessionId": "00000000-0000-0000-0000-000000000000", "cwd": "/x"}"#,
            b"\0\0\0garbage",
            b"\xff\xfe\x80}",
        ];
        for tail in tails {
            let mut raw = clean.clone().into_bytes();
            raw.extend_from_slice(tail);
            let (record, trailing) = read_claude_record(&raw).unwrap();
            let clean_tail = tail.iter().all(u8::is_ascii_whitespace);
            assert_eq!(
                trailing,
                if clean_tail { 0 } else { tail.len() },
                "{tail:?}"
            );
            assert_eq!(record.pid, 7);
            assert_eq!(record.session_id, id);
            assert_eq!(record.cwd, Path::new("/w/mono"));
            assert_eq!(
                record.messaging_socket_path.as_deref(),
                Some(Path::new("/s/in.sock"))
            );
            assert_eq!(record.name.as_deref(), Some("dev"));
            assert_eq!(record.status.as_deref(), Some("busy"));
            assert_eq!(record.kind.as_deref(), Some("interactive"));
        }
    }

    /* REQ-053: AC-3: A record that is empty, cut short, not an object, not
    UTF-8 inside its first value, or missing or mistyping pid, sessionId or
    cwd is refused with the parser's reason. */
    #[test]
    fn refuses_a_record_without_a_complete_first_object() {
        let id = Uuid::nil();
        let clean = format!(r#"{{"pid": 7, "sessionId": "{id}", "cwd": "/w"}}"#);
        let refused: Vec<Vec<u8>> = vec![
            b"".to_vec(),
            b"  \n".to_vec(),
            clean.as_bytes()[..clean.len() / 2].to_vec(),
            format!("[{clean}]").into_bytes(),
            format!(r#"[7, "{id}", "/w"]"#).into_bytes(),
            b"\x01{}".to_vec(),
            br#""text""#.to_vec(),
            format!(r#"{{"sessionId": "{id}", "cwd": "/w"}}"#).into_bytes(),
            br#"{"pid": 7, "cwd": "/w"}"#.to_vec(),
            format!(r#"{{"pid": 7, "sessionId": "{id}"}}"#).into_bytes(),
            format!(r#"{{"pid": "7", "sessionId": "{id}", "cwd": "/w"}}"#).into_bytes(),
            br#"{"pid": 7, "sessionId": "not-a-uuid", "cwd": "/w"}"#.to_vec(),
            format!(r#"{{"pid": 7, "sessionId": "{id}", "cwd": 3}}"#).into_bytes(),
            [
                format!(r#"{{"pid": 7, "sessionId": "{id}", "cwd": "/w"#).as_bytes(),
                b"\xff\"}",
            ]
            .concat(),
            b"\xff\xfe{}".to_vec(),
        ];
        for raw in refused {
            let reason = read_claude_record(&raw).err().map(|e| e.to_string());
            assert!(reason.is_some_and(|e| !e.is_empty()), "{raw:?}");
        }
    }

    /* REQ-053: AC-4: A whitespace-only tail logs nothing; another tail logs
    one warning with the path and the byte count; an ignored record logs its
    path and the parser's reason. */
    #[test]
    fn reports_a_tail_with_its_path_and_byte_count() {
        let path = Path::new("/c/sessions/41.json");
        let clean = format!(
            r#"{{"pid": 7, "sessionId": "{}", "cwd": "/w"}}"#,
            Uuid::nil()
        );
        let report = |raw: &str| record_report(path, &read_claude_record(raw.as_bytes()));
        assert_eq!(report(&clean), None);
        assert_eq!(report(&format!("{clean}\n  ")), None);
        assert_eq!(
            report(&format!("{clean}\"}}")).as_deref(),
            Some("Warning: ignoring 2 trailing bytes in Claude session record /c/sessions/41.json")
        );
        let ignored = report(&clean[..10]).unwrap();
        assert!(
            ignored
                .starts_with("Ignoring unsupported Claude session record /c/sessions/41.json: EOF"),
            "{ignored}"
        );
    }

    /* REQ-053: AC-5: A damaged record is reported once per file and process
    until its content changes; a record that reads clean or is gone forgets it. */
    #[test]
    fn reports_a_damaged_record_once_until_it_changes() {
        let mut reported = RecordReports::default();
        let a = Path::new("/c/sessions/1.json");
        let b = Path::new("/c/sessions/2.json");
        assert!(reported.first(a, b"x}"));
        assert!(!reported.first(a, b"x}"));
        assert!(reported.first(b, b"x}"));
        assert!(reported.first(a, b"y}"));
        assert!(!reported.first(a, b"y}"));
        reported.clear(a);
        assert!(reported.first(a, b"y}"));
        reported.keep_only(&[b.to_path_buf()]);
        assert!(reported.first(a, b"y}"));
        assert!(!reported.first(b, b"x}"));
    }

    /* REQ-053: AC-1, AC-3: A record with trailing bytes (an extra brace,
    invalid UTF-8) still lists its session, and the ignored records next to it
    take out no other session, on every discovery. */
    #[tokio::test]
    async fn discovers_sessions_next_to_damaged_records() {
        let home = tempfile::tempdir().unwrap();
        let records = home.path().join("sessions");
        std::fs::create_dir(&records).unwrap();
        let socket = home.path().join("inbox.sock");
        std::fs::write(&socket, b"").unwrap();
        let pid = std::process::id();
        let clean = record_json(pid, &socket);
        let mut damaged = format!("{}}}", record_json(pid, &socket)).into_bytes();
        damaged.extend_from_slice(b"\xff tail");
        std::fs::write(records.join("1.json"), &clean).unwrap();
        std::fs::write(records.join("2.json"), &damaged).unwrap();
        std::fs::write(records.join("3.json"), b"").unwrap();
        std::fs::write(records.join("4.json"), &clean.as_bytes()[..20]).unwrap();
        std::fs::write(records.join("5.json"), b"\xff\xfe").unwrap();
        let sources = Sources {
            codex_home: home.path().join("codex"),
            claude_home: home.path().to_path_buf(),
        };
        for _ in 0..2 {
            let sessions = discover_claude(&sources).await.unwrap();
            assert_eq!(sessions.len(), 2);
            assert!(sessions.iter().all(|s| s.pid == pid && s.project == "mono"));
        }
    }

    /* REQ-015: Codex metadata is read while Codex has checkpointed its WAL
    away (no -wal or -shm file), when a read-only open cannot start. */
    #[tokio::test]
    async fn reads_a_checkpointed_wal_database() {
        use std::os::unix::fs::PermissionsExt;

        struct RestoreDirectory(std::path::PathBuf, std::fs::Permissions);
        impl Drop for RestoreDirectory {
            fn drop(&mut self) {
                if let Err(error) = std::fs::set_permissions(&self.0, self.1.clone()) {
                    eprintln!("Could not restore fixture directory permissions: {error}");
                }
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("readonly");
        std::fs::create_dir(&locked).unwrap();
        let database = locked.join("state_5.sqlite");
        let created = std::process::Command::new("/usr/bin/sqlite3")
            .arg(&database)
            .arg("pragma journal_mode=wal; create table threads(id text); insert into threads values('a'); pragma wal_checkpoint(truncate);")
            .output()
            .unwrap();
        assert!(created.status.success());
        // Apple's sqlite3 keeps its WAL on close; Codex's SQLite removes it.
        for side in ["state_5.sqlite-wal", "state_5.sqlite-shm"] {
            let path = locked.join(side);
            if path.exists() {
                std::fs::remove_file(path).unwrap();
            }
        }
        let original = std::fs::metadata(&locked).unwrap().permissions();
        let _restore = RestoreDirectory(locked.clone(), original);
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        let plain = sqlite_json(&database.to_string_lossy(), "SELECT id FROM threads")
            .await
            .unwrap();
        assert!(
            !plain.status.success(),
            "the read-only open fails as in Codex's state: {}",
            String::from_utf8_lossy(&plain.stderr)
        );
        assert!(!locked.join("state_5.sqlite-wal").exists());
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
