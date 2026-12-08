//! Antigravity session discovery and CLI delivery.
//!
//! Live Antigravity conversations hold `<uuid>.lock` files under
//! `~/.gemini/antigravity/presence/` (opened by `language_server`). Metadata
//! (title, workspace URIs, run status, parent conversation) lives in
//! `~/.gemini/antigravity/conversation_summaries.db`, with a fallback to
//! `~/.gemini/config/projects/<project_id>.json` when `workspace_uris` is empty.
use super::{Session, Sources, project_name};
use crate::domain::{Delivery, Provider, SessionId};
use anyhow::{Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{fs, process::Command, time::timeout};
use uuid::Uuid;

#[cfg(unix)]
const LSOF: &str = if cfg!(target_os = "macos") {
    "/usr/sbin/lsof"
} else {
    "/usr/bin/lsof"
};

/// Metadata row for one Antigravity conversation from `conversation_summaries.db`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AntigravityRecord {
    pub id: Uuid,
    pub title: String,
    pub workspace_uris: String,
    pub status: String,
    pub project_id: String,
    pub parent_conversation_id: String,
    pub killed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectFile {
    project_resources: Option<ProjectResources>,
}
#[derive(Deserialize)]
struct ProjectResources {
    #[serde(default)]
    resources: Vec<ProjectResource>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectResource {
    folder_uri: Option<String>,
}

/// Decodes a `file://` URI into an absolute filesystem path. Pure.
pub fn parse_file_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let raw = if let Some(after_host) = rest.strip_prefix("localhost/") {
        format!("/{after_host}")
    } else if rest.starts_with('/') {
        rest.to_owned()
    } else {
        return None;
    };
    let decoded = percent_decode(&raw)?;
    let path = PathBuf::from(decoded);
    (path.is_absolute() && !path.as_os_str().is_empty()).then_some(path)
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_val(bytes[i + 1])?;
            let lo = hex_val(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// First valid absolute path from `workspace_uris` JSON array. Pure.
pub fn parse_workspace_uris(raw: &str) -> Option<PathBuf> {
    let uris: Vec<String> = serde_json::from_str(raw).ok()?;
    uris.iter().find_map(|uri| parse_file_uri(uri))
}

/// First valid `folderUri` from an Antigravity project JSON file. Pure.
pub fn parse_project_folder(raw: &str) -> Option<PathBuf> {
    let project: ProjectFile = serde_json::from_str(raw).ok()?;
    project
        .project_resources?
        .resources
        .iter()
        .find_map(|r| r.folder_uri.as_deref().and_then(parse_file_uri))
}

/// Maps Antigravity's `CASCADE_RUN_STATUS_*` string to a bridge session status. Pure.
pub fn map_status(raw: &str) -> &'static str {
    match raw {
        "CASCADE_RUN_STATUS_RUNNING" => "running",
        "CASCADE_RUN_STATUS_IDLE" => "idle",
        _ => "open",
    }
}

/// Builds a [`Session`] from an Antigravity metadata record, its live host PID,
/// and its resolved workspace directory. Pure.
pub fn build_session(record: &AntigravityRecord, pid: u32, cwd: PathBuf) -> Session {
    let title = record.title.trim();
    let name = if title.is_empty() {
        record.id.to_string()
    } else {
        title.to_owned()
    };
    let kind = if record.parent_conversation_id.trim().is_empty() {
        "session"
    } else {
        "subagent"
    };
    Session {
        session_id: SessionId {
            provider: Provider::Antigravity,
            id: record.id,
        }
        .to_string(),
        agent: Provider::Antigravity,
        project: project_name(&cwd),
        cwd,
        name,
        status: map_status(&record.status).into(),
        kind: kind.into(),
        host: None,
        waiting_for: None,
        restart: None,
        working_on: None,
        no_issue: false,
        pid,
        client_pid: None,
        socket: None,
    }
}

/// Picks the calling Antigravity session among `sessions` hosted by an ancestor
/// process of the MCP server. Narrows by `cwd`, then by `"running"` status when
/// multiple tabs share one `language_server` process. Pure.
pub fn select_caller(
    sessions: &[Session],
    ancestors: &[u32],
    cwd: Option<&Path>,
) -> std::result::Result<Option<String>, String> {
    let matches: Vec<&Session> = sessions
        .iter()
        .filter(|s| {
            s.agent == Provider::Antigravity && !s.is_subagent() && ancestors.contains(&s.pid)
        })
        .collect();
    if matches.is_empty() {
        return Ok(None);
    }
    if matches.len() == 1 {
        return Ok(Some(matches[0].session_id.clone()));
    }
    let by_cwd: Vec<&Session> = match cwd {
        Some(dir) => {
            let narrowed: Vec<&Session> =
                matches.iter().copied().filter(|s| s.cwd == dir).collect();
            if narrowed.is_empty() {
                matches
            } else {
                narrowed
            }
        }
        None => matches,
    };
    if by_cwd.len() == 1 {
        return Ok(Some(by_cwd[0].session_id.clone()));
    }
    let running: Vec<&Session> = by_cwd
        .iter()
        .copied()
        .filter(|s| s.status == "running")
        .collect();
    if running.len() == 1 {
        return Ok(Some(running[0].session_id.clone()));
    }
    Err(format!(
        "Multiple live Antigravity sessions share this host ({}); pass conversationId metadata or set ANTIGRAVITY_CONVERSATION_ID.",
        by_cwd.len()
    ))
}

fn safe_project_id(id: &str) -> bool {
    !id.is_empty()
        && !id.contains('/')
        && !id.contains('\\')
        && !id.contains("..")
        && !id.contains('\0')
}

/// Reads metadata for `live_pids` from `conversation_summaries.db` and resolves
/// workspace directories from `workspace_uris` or `gemini_config/projects/`.
fn load_sessions(
    db_path: &Path,
    projects_dir: &Path,
    live_pids: &BTreeMap<Uuid, u32>,
) -> Result<Vec<Session>> {
    if !db_path.exists() || live_pids.is_empty() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("Opening {}", db_path.display()))?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let mut stmt = conn.prepare(
        "SELECT title, workspace_uris, status, project_id, parent_conversation_id, killed \
         FROM conversation_summaries WHERE conversation_id = ?1",
    )?;
    let mut sessions = Vec::new();
    for (&id, &pid) in live_pids {
        let row = stmt.query_row([id.to_string()], |row| {
            let killed: i64 = row.get(5).unwrap_or(0);
            Ok(AntigravityRecord {
                id,
                title: row.get::<_, String>(0).unwrap_or_default(),
                workspace_uris: row.get::<_, String>(1).unwrap_or_default(),
                status: row.get::<_, String>(2).unwrap_or_default(),
                project_id: row.get::<_, String>(3).unwrap_or_default(),
                parent_conversation_id: row.get::<_, String>(4).unwrap_or_default(),
                killed: killed != 0,
            })
        });
        let record = match row {
            Ok(record) => record,
            Err(rusqlite::Error::QueryReturnedNoRows) => continue,
            Err(e) => return Err(e.into()),
        };
        if record.killed {
            continue;
        }
        let cwd = parse_workspace_uris(&record.workspace_uris).or_else(|| {
            safe_project_id(&record.project_id)
                .then(|| projects_dir.join(format!("{}.json", record.project_id)))
                .and_then(|path| std::fs::read_to_string(path).ok())
                .and_then(|raw| parse_project_folder(&raw))
        });
        let Some(cwd) = cwd else {
            continue;
        };
        sessions.push(build_session(&record, pid, cwd));
    }
    sessions.sort_by(|a, b| (&a.project, &a.session_id).cmp(&(&b.project, &b.session_id)));
    Ok(sessions)
}

#[cfg(unix)]
async fn live_presence_locks(
    presence_dir: &Path,
    db_path: &Path,
    shared_host: bool,
) -> Result<BTreeMap<Uuid, u32>> {
    let mut lock_files = Vec::new();
    match fs::read_dir(presence_dir).await {
        Ok(mut entries) => {
            while let Some(entry) = entries.next_entry().await? {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "lock")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && let Ok(id) = Uuid::parse_str(stem)
                {
                    lock_files.push((id, path));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.into()),
    }
    if lock_files.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut cmd = Command::new(LSOF);
    cmd.args(["-nP", "-Fpn", "--"]);
    if shared_host && db_path.exists() {
        cmd.arg(db_path);
    }
    for (_, path) in &lock_files {
        cmd.arg(path);
    }
    cmd.kill_on_drop(true);
    let output = timeout(Duration::from_secs(5), cmd.output())
        .await
        .context("Antigravity presence scan timed out")??;
    anyhow::ensure!(
        output.status.success() || output.status.code() == Some(1),
        "lsof failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut live = BTreeMap::new();
    let mut host_pid: Option<u32> = None;
    let mut pid = 0u32;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(raw_pid) = line.strip_prefix('p') {
            pid = raw_pid.parse().context("Invalid lsof PID")?;
        } else if let Some(raw_path) = line.strip_prefix('n') {
            if pid == 0 {
                continue;
            }
            let path = Path::new(raw_path);
            if shared_host && path.file_name() == db_path.file_name() {
                host_pid.get_or_insert(pid);
            } else if path.extension().is_some_and(|ext| ext == "lock")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && let Ok(id) = Uuid::parse_str(stem)
            {
                host_pid.get_or_insert(pid);
                live.entry(id).or_insert(pid);
            }
        }
    }
    // Antigravity Desktop's shared language_server may release individual
    // presence lock FDs while keeping tabs open and holding the summaries DB.
    // CLI sessions (`agy`) own one process per session and leave stale lock
    // files after exit, so CLI discovery only trusts directly held FDs.
    if shared_host && let Some(host) = host_pid {
        for (id, _) in lock_files {
            live.entry(id).or_insert(host);
        }
    }
    Ok(live)
}

#[cfg(not(unix))]
pub async fn discover_antigravity(_sources: &Sources) -> Result<Vec<Session>> {
    Ok(Vec::new())
}

#[cfg(unix)]
async fn discover_antigravity_dir(
    app_dir: &Path,
    projects_dir: &Path,
    shared_host: bool,
) -> Result<Vec<Session>> {
    let presence_dir = app_dir.join("presence");
    let db_path = app_dir.join("conversation_summaries.db");
    let live = live_presence_locks(&presence_dir, &db_path, shared_host).await?;
    if live.is_empty() {
        return Ok(Vec::new());
    }
    let projects_dir = projects_dir.to_path_buf();
    tokio::task::spawn_blocking(move || load_sessions(&db_path, &projects_dir, &live)).await?
}

#[cfg(unix)]
pub async fn discover_antigravity(sources: &Sources) -> Result<Vec<Session>> {
    let projects_dir = sources.gemini_config.join("projects");
    let mut sessions =
        discover_antigravity_dir(&sources.antigravity_home, &projects_dir, true).await?;
    let cli_dir = sources.antigravity_home.with_file_name("antigravity-cli");
    if cli_dir != sources.antigravity_home && cli_dir.exists() {
        sessions.extend(discover_antigravity_dir(&cli_dir, &projects_dir, false).await?);
    }
    let ide_dir = sources.antigravity_home.with_file_name("antigravity-ide");
    if ide_dir != sources.antigravity_home && ide_dir.exists() {
        sessions.extend(discover_antigravity_dir(&ide_dir, &projects_dir, true).await?);
    }
    sessions.sort_by(|a, b| (&a.project, &a.session_id).cmp(&(&b.project, &b.session_id)));
    sessions.dedup_by(|a, b| a.session_id == b.session_id);
    Ok(sessions)
}

/// Delivers a bridged message to an Antigravity session via `agy --conversation <id> -p <text>`.
/// Antigravity Desktop conversations do not share the CLI trajectory store; in that case
/// delivery is refused cleanly so callers know the recipient can read via `read_channel`.
pub async fn deliver(id: &Uuid, text: &str) -> Delivery {
    let agy = std::env::var_os("SESSION_BRIDGE_AGY_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("agy"));
    let mut cmd = Command::new(&agy);
    cmd.args([
        "--conversation",
        &id.to_string(),
        "-p",
        text,
        "--print-timeout",
        "25s",
    ]);
    cmd.kill_on_drop(true);
    match timeout(Duration::from_secs(30), cmd.output()).await {
        Ok(Ok(output)) if output.status.success() => Delivery::Delivered,
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let combined = format!("{stderr}{stdout}");
            if combined.contains("trajectory not found") {
                Delivery::Refused {
                    reason: "Antigravity Desktop has no native inbox; the recipient can read this message via read_channel".into(),
                }
            } else {
                let detail = combined.trim();
                let reason = if detail.is_empty() {
                    format!("agy exited with {}", output.status)
                } else {
                    format!("agy delivery failed: {}", detail.chars().take(200).collect::<String>())
                };
                Delivery::Refused { reason }
            }
        }
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Delivery::Refused {
            reason: "Antigravity CLI (agy) is not installed; the recipient can read this message via read_channel".into(),
        },
        Ok(Err(e)) => Delivery::Refused {
            reason: format!("Could not launch agy: {e}"),
        },
        Err(_) => Delivery::Uncertain {
            reason: "Antigravity CLI delivery timed out after 30s; inspect recipient before retrying".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-001: Antigravity workspace URIs decode to absolute local directories without exposing conversation content. */
    #[test]
    fn parses_file_uris_and_workspace_lists() {
        assert_eq!(
            parse_file_uri("file:///Users/alexeus/my%20repo/mono"),
            Some(PathBuf::from("/Users/alexeus/my repo/mono"))
        );
        assert_eq!(
            parse_file_uri("file://localhost/tmp/work"),
            Some(PathBuf::from("/tmp/work"))
        );
        assert_eq!(parse_file_uri("https://example.com/a"), None);
        assert_eq!(parse_file_uri("file://relative"), None);
        assert_eq!(
            parse_workspace_uris(r#"["file:///Users/alexeus/iosya/upgraide-v2/mono"]"#),
            Some(PathBuf::from("/Users/alexeus/iosya/upgraide-v2/mono"))
        );
        assert_eq!(parse_workspace_uris("[]"), None);
        assert_eq!(parse_workspace_uris(""), None);
    }

    /* REQ-001: Antigravity project files supply a fallback workspace folder when workspace_uris is empty. */
    #[test]
    fn parses_project_folder_fallback() {
        let raw = r#"{
            "id": "d7cd3ce6-7824-4f1e-82b0-d3a319a344d5",
            "name": "mono",
            "projectResources": {
                "resources": [
                    { "folderUri": "file:///Users/alexeus/iosya/upgraide-v2/mono" }
                ]
            }
        }"#;
        assert_eq!(
            parse_project_folder(raw),
            Some(PathBuf::from("/Users/alexeus/iosya/upgraide-v2/mono"))
        );
    }

    /* REQ-006: Antigravity MCP caller selection narrows by ancestor PID, working directory, and active run status. */
    #[test]
    fn selects_antigravity_caller_by_pid_cwd_and_running_status() {
        let id1 = Uuid::new_v4();
        let id2 = Uuid::new_v4();
        let s1 = build_session(
            &AntigravityRecord {
                id: id1,
                title: "Tab 1".into(),
                workspace_uris: String::new(),
                status: "CASCADE_RUN_STATUS_IDLE".into(),
                project_id: String::new(),
                parent_conversation_id: String::new(),
                killed: false,
            },
            700,
            PathBuf::from("/work/mono"),
        );
        let s2 = build_session(
            &AntigravityRecord {
                id: id2,
                title: "Tab 2".into(),
                workspace_uris: String::new(),
                status: "CASCADE_RUN_STATUS_RUNNING".into(),
                project_id: String::new(),
                parent_conversation_id: String::new(),
                killed: false,
            },
            700,
            PathBuf::from("/work/mono"),
        );
        assert_eq!(
            select_caller(
                &[s1.clone(), s2.clone()],
                &[700],
                Some(Path::new("/work/mono"))
            ),
            Ok(Some(format!("antigravity:{id2}")))
        );
        assert_eq!(
            select_caller(&[s1], &[700], None),
            Ok(Some(format!("antigravity:{id1}")))
        );
        assert_eq!(select_caller(&[s2], &[999], None), Ok(None));
    }

    /* REQ-001: Antigravity discovery reads live session metadata from conversation_summaries.db and skips killed rows. */
    #[test]
    fn loads_sessions_from_sqlite_and_project_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("conversation_summaries.db");
        let projects_dir = dir.path().join("projects");
        std::fs::create_dir_all(&projects_dir).unwrap();
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                title TEXT NOT NULL DEFAULT '',
                workspace_uris TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT '',
                project_id TEXT NOT NULL DEFAULT '',
                parent_conversation_id TEXT NOT NULL DEFAULT '',
                killed INTEGER NOT NULL DEFAULT 0
            );",
        )
        .unwrap();
        let id1 = Uuid::new_v4();
        let id2 = Uuid::new_v4();
        let id_killed = Uuid::new_v4();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Main', '[\"file:///work/alpha\"]', 'CASCADE_RUN_STATUS_RUNNING', 'p1', '', 0)",
            [id1.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, '', '', 'CASCADE_RUN_STATUS_IDLE', 'proj-2', '', 0)",
            [id2.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 'Dead', '[\"file:///work/alpha\"]', 'CASCADE_RUN_STATUS_IDLE', 'p1', '', 1)",
            [id_killed.to_string()],
        )
        .unwrap();
        std::fs::write(
            projects_dir.join("proj-2.json"),
            r#"{"projectResources":{"resources":[{"folderUri":"file:///work/beta"}]}}"#,
        )
        .unwrap();

        let mut live = BTreeMap::new();
        live.insert(id1, 100);
        live.insert(id2, 100);
        live.insert(id_killed, 100);

        let sessions = load_sessions(&db_path, &projects_dir, &live).unwrap();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].project, "alpha");
        assert_eq!(sessions[0].name, "Main");
        assert_eq!(sessions[0].status, "running");
        assert_eq!(sessions[0].agent, Provider::Antigravity);
        assert_eq!(sessions[1].project, "beta");
        assert_eq!(sessions[1].name, id2.to_string());
        assert_eq!(sessions[1].status, "idle");
    }
}
