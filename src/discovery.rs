use crate::domain::{Provider, SessionId};
use crate::text::is_format;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub mod antigravity;
#[cfg(unix)]
pub(crate) mod native;
mod round;
pub use round::{Discovered, Last, Part, Reports, Round, settle};

/// What discovery has logged, shared by every round of this process.
static REPORTS: std::sync::LazyLock<std::sync::Mutex<Reports>> =
    std::sync::LazyLock::new(Default::default);

/// The line to log for `agent`'s part of a round, if any (REQ-015 A-1 D-5).
pub fn report(agent: &Provider, part: &Part) -> Option<String> {
    REPORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note(agent, part)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub session_id: String,
    pub agent: Provider,
    pub project: String,
    pub cwd: PathBuf,
    pub name: String,
    pub status: String,
    pub kind: String,
    /// The paired bridge that owns a remote session; `None` for local sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// What the session waits for from its user, as a short label
    /// ([`waiting_label`]); `None` when it does not wait or the bridge cannot
    /// tell (REQ-042).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    /// For a local session: whether the user can restart it, or why not
    /// (REQ-049), from its launch record, host and process only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<RestartView>,
    /// The session's current issue, derived from this laptop's issues
    /// store when the session is listed (REQ-043 A-2 W-1, W-3, W-6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_on: Option<crate::issues::working::WorkingOn>,
    /// A live local session that holds no open issue and does not
    /// coordinate (REQ-043 A-2 W-4).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_issue: bool,
    #[serde(skip)]
    pub pid: u32,
    /// For a Codex session the bridge started on the user's app server: the
    /// pid of its own terminal client, while that is alive (#82). `pid` is
    /// then the app server's, shared by every such session. Set only on
    /// unix, where the launch process execs the agent; never on the wire.
    #[serde(skip)]
    pub client_pid: Option<u32>,
    #[serde(skip)]
    pub socket: Option<PathBuf>,
}
impl Session {
    pub fn is_subagent(&self) -> bool {
        self.kind == "subagent"
    }
    /// The user on this laptop: no project or directory of its own (REQ-019).
    pub fn user(id: &SessionId) -> Self {
        Self {
            session_id: id.to_string(),
            agent: Provider::User,
            project: "user".into(),
            cwd: PathBuf::new(),
            name: "user".into(),
            status: "user".into(),
            kind: "user".into(),
            host: None,
            waiting_for: None,
            restart: None,
            working_on: None,
            no_issue: false,
            pid: 0,
            client_pid: None,
            socket: None,
        }
    }
    /// An internal notification identity, scoped to this installation and project.
    pub(crate) fn bridge(user: &SessionId, project: &Path) -> Self {
        let id = SessionId {
            provider: Provider::Bridge,
            id: Uuid::new_v5(
                &Uuid::NAMESPACE_URL,
                format!("session-bridge:{user}/machine/{}", project.display()).as_bytes(),
            ),
        };
        Self {
            session_id: id.to_string(),
            agent: Provider::Bridge,
            project: project_name(project),
            cwd: project.to_path_buf(),
            name: "session-bridge".into(),
            status: "notification".into(),
            kind: "bridge".into(),
            host: None,
            waiting_for: None,
            restart: None,
            working_on: None,
            no_issue: false,
            pid: 0,
            client_pid: None,
            socket: None,
        }
    }
    /// The user posting in a project's channel (REQ-020): an address of its
    /// own per project, so answers to the channel come back to the channel.
    pub fn in_channel(user: &SessionId, project: &str) -> Self {
        let id = SessionId {
            provider: Provider::User,
            id: Uuid::new_v5(
                &Uuid::NAMESPACE_URL,
                format!("session-bridge:{user}/channel/{project}").as_bytes(),
            ),
        };
        Self {
            project: project.into(),
            name: format!("#{project}"),
            kind: "channel".into(),
            ..Self::user(&id)
        }
    }
    /// The project channel of a user address, if it is one.
    pub fn channel(&self) -> Option<&str> {
        match self.agent {
            Provider::User => self.name.strip_prefix('#'),
            _ => None,
        }
    }
    /// How people read this party: "name (project)", "user" or "user in
    /// #project", plus its host.
    pub fn label(&self) -> String {
        let base = match (&self.agent, self.channel()) {
            (Provider::User, Some(channel)) => format!("user in #{channel}"),
            (Provider::User, None) => "user".to_owned(),
            _ => format!("{} ({})", self.name, self.project),
        };
        match &self.host {
            Some(host) => format!("{base} on {host}"),
            None => base,
        }
    }
    /// The user takes part in every project; a session matches by name or path.
    pub fn matches_project(&self, project: &str) -> bool {
        if self.agent == Provider::User {
            return true;
        }
        if Path::new(project).is_absolute() {
            self.cwd == Path::new(project)
        } else {
            self.project == project
        }
    }
}

#[derive(Debug, Clone)]
pub struct Sources {
    pub codex_home: PathBuf,
    pub claude_home: PathBuf,
    pub antigravity_home: PathBuf,
    pub gemini_config: PathBuf,
}

#[derive(Deserialize)]
struct CodexRecord {
    #[serde(rename = "type")]
    kind: String,
    payload: CodexMeta,
}
#[derive(Deserialize)]
struct CodexMeta {
    id: Uuid,
    cwd: PathBuf,
    source: serde_json::Value,
}

pub fn parse_codex_record(raw: &str, pid: u32) -> Result<Session> {
    let record: CodexRecord = serde_json::from_str(raw)?;
    anyhow::ensure!(record.kind == "session_meta", "Missing session metadata");
    let meta = record.payload;
    let kind = if meta.source.is_object() {
        "subagent"
    } else {
        "session"
    };
    Ok(Session {
        session_id: SessionId {
            provider: Provider::Codex,
            id: meta.id,
        }
        .to_string(),
        agent: Provider::Codex,
        project: project_name(&meta.cwd),
        cwd: meta.cwd,
        name: meta.id.to_string(),
        status: "open".into(),
        kind: kind.into(),
        host: None,
        waiting_for: None,
        restart: None,
        working_on: None,
        no_issue: false,
        pid,
        client_pid: None,
        socket: None,
    })
}

/// Whether a listed session can be restarted (REQ-049): `{"ok": true}` or
/// `{"refused": "<why>"}`; for the session that holds root (REQ-057)
/// `{"holds_root": true, "refused": "<the one text>"}`, so the page offers
/// neither Close nor Restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holds_root: Option<bool>,
}

/// The longest waiting label, in characters (REQ-042).
pub const WAITING_LABEL_MAX: usize = 40;

/// A waiting label as the bridge shows it (REQ-042), in this order: each
/// whitespace character becomes a space, other control and format
/// characters are dropped, runs of spaces collapse to one, the rest is
/// trimmed, cut to [`WAITING_LABEL_MAX`] characters and trimmed again;
/// `None` when nothing is left. Never read for its meaning. Pure.
pub fn waiting_label(raw: &str) -> Option<String> {
    let kept: String = raw
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !(c.is_control() || is_format(*c)))
        .collect();
    let collapsed = kept
        .split(' ')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let cut: String = collapsed.chars().take(WAITING_LABEL_MAX).collect();
    let label = cut.trim();
    (!label.is_empty()).then(|| label.to_owned())
}

pub fn project_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}
pub use crate::platform::{ancestor_pids, is_alive};

/// The sessions of both agents now, all or nothing (the CLI and MCP): the
/// first failure's reason when either agent's read fails.
pub async fn discover(sources: &Sources) -> Result<Vec<Session>> {
    let round = round(sources, &Last::default()).await;
    match round.why() {
        Some(why) => Err(anyhow::anyhow!(why.to_owned())),
        None => Ok(round.sessions()),
    }
}

/// How long the Codex part of [`round`] may take in all: `ps` and `lsof`
/// together (REQ-015 A-1 N3).
pub const CODEX_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The live local sessions that hold the name of the ended session
/// `ended_id` (its last known record `ended`), within `scope`: the
/// message's saved project, or else the ended session's own folder
/// (REQ-038 A-1, D-1). A session without a name of its own (its name is
/// its id) has none. Pure.
pub fn successors(
    ended_id: &str,
    ended: Option<&Session>,
    scope: Option<&str>,
    live: &[Session],
) -> Vec<String> {
    let Some(ended) = ended else {
        return Vec::new();
    };
    let bare = ended_id.split_once(':').map_or(ended_id, |(_, id)| id);
    if ended.name.is_empty() || ended.name == ended_id || ended.name == bare {
        return Vec::new();
    }
    let mut ids: Vec<String> = live
        .iter()
        .filter(|s| s.host.is_none() && s.agent != Provider::User)
        .filter(|s| s.session_id != ended_id && s.name == ended.name)
        .filter(|s| match scope {
            Some(project) => s.matches_project(project),
            None => s.cwd == ended.cwd,
        })
        .map(|s| s.session_id.clone())
        .collect();
    ids.sort();
    ids
}

/// Windows has no native session discovery yet: the Claude named-pipe inbox
/// and the Codex handle scan are not implemented there.
#[cfg(not(unix))]
pub async fn round(_sources: &Sources, _last: &Last) -> Round {
    Round {
        codex: Part::Read(Vec::new()),
        claude: Part::Read(Vec::new()),
        antigravity: Part::Read(Vec::new()),
    }
}
/// One unconditional round (the daemon's start and its in-loop refresh):
/// Codex's state probe, then its scan of the Codex processes, under one
/// limit, joined with Claude's and Antigravity's reads. A failed part keeps
/// `last`'s live sessions (REQ-015 A-1 D-1..D-3).
#[cfg(unix)]
pub async fn round(sources: &Sources, last: &Last) -> Round {
    let codex = codex_part(sources, tokio::time::Instant::now() + CODEX_LIMIT);
    let (codex, claude, antigravity) = tokio::join!(
        codex,
        native::discover_claude(sources),
        antigravity::discover_antigravity(sources)
    );
    Round {
        codex: settle(codex, last.codex.as_deref(), &is_alive),
        claude: settle(
            claude.map_err(claude_failed),
            last.claude.as_deref(),
            &is_alive,
        ),
        antigravity: settle(
            antigravity.map_err(antigravity_failed),
            last.antigravity.as_deref(),
            &is_alive,
        ),
    }
}
/// Codex's state probe, then its scan, both by `deadline`.
#[cfg(unix)]
async fn codex_part(
    sources: &Sources,
    deadline: tokio::time::Instant,
) -> std::result::Result<Vec<Session>, String> {
    let state = tokio::time::timeout_at(deadline, native::codex_state(sources))
        .await
        .map_err(|_| format!("Codex state probe failed: timed out after {CODEX_LIMIT:?}"))?
        .map_err(|e| format!("Codex state probe failed: {e:#}"))?;
    tokio::time::timeout_at(deadline, native::discover_codex(sources, &state.pids))
        .await
        .map_err(|_| format!("Codex scan failed: timed out after {CODEX_LIMIT:?}"))?
        .map_err(|e| format!("Codex scan failed: {e:#}"))
}
#[cfg(unix)]
fn claude_failed(e: anyhow::Error) -> String {
    format!("Claude session read failed: {e:#}")
}
#[cfg(unix)]
fn antigravity_failed(e: anyhow::Error) -> String {
    format!("Antigravity session scan failed: {e:#}")
}

/// What the expensive Codex scan depends on: the Codex processes and the
/// thread lock files (name, size, modification time).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexState {
    pub pids: Vec<u32>,
    pub locks: Vec<(String, u64, std::time::SystemTime)>,
}

/// Whether the Codex scan must run again: Codex's state changed, nothing was
/// scanned yet, or the last scan is older than the safety interval.
pub fn codex_scan_due(
    previous: Option<&CodexState>,
    now: &CodexState,
    since_scan: Option<std::time::Duration>,
    safety: std::time::Duration,
) -> bool {
    previous != Some(now) || since_scan.is_none_or(|d| d >= safety)
}

/// Discovery for the bridge's background task (REQ-015): Claude's session
/// records every time (cheap file reads); Codex's process scan (`lsof`, the
/// costly part) only when Codex's processes or lock files changed, and at
/// least every [`Watcher::SAFETY`]. Between scans the last Codex sessions are
/// kept while their process lives, and so is an agent's last list when its
/// read fails (REQ-015 A-1).
#[derive(Debug, Default)]
pub struct Watcher {
    #[cfg(unix)]
    state: Option<CodexState>,
    #[cfg(unix)]
    scanned_at: Option<std::time::Instant>,
    last: Last,
}
/// What the Watcher's Codex read gave.
#[cfg(unix)]
#[derive(Debug)]
enum CodexRead {
    /// The state probe failed (D-2): no scan ran.
    Probe(String),
    /// Codex's state is as scanned last, recently: no scan was due.
    Unchanged,
    /// A scan of this state ran (D-3 when it failed).
    Scanned(CodexState, std::result::Result<Vec<Session>, String>),
}
impl Watcher {
    pub const SAFETY: std::time::Duration = std::time::Duration::from_secs(30);

    /// An explicitly requested round must inspect current native state even
    /// if the periodic Codex scan would otherwise reuse its cache.
    pub async fn discover_now(&mut self, sources: &Sources) -> Round {
        let found = round(sources, &self.last).await;
        self.last.update(&found);
        #[cfg(unix)]
        {
            self.state = None;
            self.scanned_at = None;
        }
        found
    }

    #[cfg(not(unix))]
    pub async fn discover(&mut self, sources: &Sources) -> Round {
        let round = round(sources, &self.last).await;
        self.last.update(&round);
        round
    }
    /// One round. Each command keeps its own time limit; it never fails as
    /// a whole.
    #[cfg(unix)]
    pub async fn discover(&mut self, sources: &Sources) -> Round {
        let previous = self.state.clone();
        let since = self.scanned_at.map(|t| t.elapsed());
        let codex = async {
            let now = match native::codex_state(sources).await {
                Ok(now) => now,
                Err(e) => return CodexRead::Probe(format!("Codex state probe failed: {e:#}")),
            };
            if !codex_scan_due(previous.as_ref(), &now, since, Self::SAFETY) {
                return CodexRead::Unchanged;
            }
            let found = native::discover_codex(sources, &now.pids)
                .await
                .map_err(|e| format!("Codex scan failed: {e:#}"));
            CodexRead::Scanned(now, found)
        };
        let (codex, claude, antigravity) = tokio::join!(
            codex,
            native::discover_claude(sources),
            antigravity::discover_antigravity(sources)
        );
        self.take(
            codex,
            claude.map_err(claude_failed),
            antigravity.map_err(antigravity_failed),
            &is_alive,
        )
    }
    /// Takes in one round's reads. Codex's state is taken only from a scan
    /// that succeeded, so after a failure the next round scans again.
    #[cfg(unix)]
    fn take(
        &mut self,
        codex: CodexRead,
        claude: std::result::Result<Vec<Session>, String>,
        antigravity: std::result::Result<Vec<Session>, String>,
        alive: &dyn Fn(u32) -> bool,
    ) -> Round {
        let codex = match codex {
            CodexRead::Scanned(now, Ok(found)) => {
                self.state = Some(now);
                self.scanned_at = Some(std::time::Instant::now());
                Part::Read(found)
            }
            CodexRead::Unchanged => Part::Read(
                self.last
                    .codex
                    .iter()
                    .flatten()
                    .filter(|s| alive(s.pid))
                    .cloned()
                    .collect(),
            ),
            CodexRead::Probe(why) | CodexRead::Scanned(_, Err(why)) => {
                settle(Err(why), self.last.codex.as_deref(), alive)
            }
        };
        let round = Round {
            codex,
            claude: settle(claude, self.last.claude.as_deref(), alive),
            antigravity: settle(antigravity, self.last.antigravity.as_deref(), alive),
        };
        self.last.update(&round);
        round
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-042: A waiting label keeps printable text only: control and
    format characters removed, whitespace collapsed, cut to 40 characters
    (by character), and nothing when nothing is left. */
    #[test]
    fn labels_what_a_session_waits_for() {
        assert_eq!(waiting_label("permission").as_deref(), Some("permission"));
        assert_eq!(
            waiting_label("  plan\n\tapproval\r\n ").as_deref(),
            Some("plan approval")
        );
        assert_eq!(
            waiting_label("a\u{7}b\u{1b}[31mc\u{0}").as_deref(),
            Some("ab[31mc")
        );
        assert_eq!(
            waiting_label("dia\u{200b}log\u{202e} open\u{feff}").as_deref(),
            Some("dialog open")
        );
        let long = "x".repeat(41);
        assert_eq!(
            waiting_label(&long).unwrap().chars().count(),
            WAITING_LABEL_MAX
        );
        let wide = format!("{}\u{e9}\u{e9}", "y".repeat(39));
        assert_eq!(
            waiting_label(&wide).as_deref(),
            Some(format!("{}\u{e9}", "y".repeat(39)).as_str())
        );
        assert_eq!(
            waiting_label(&format!("{} tail", "z".repeat(39))).as_deref(),
            Some("z".repeat(39).as_str()),
            "no trailing space after the cut"
        );
        assert_eq!(waiting_label("a \u{200b} b").as_deref(), Some("a b"));
        assert_eq!(
            waiting_label("line\none\ttab").as_deref(),
            Some("line one tab")
        );
        assert_eq!(
            waiting_label(&format!("{} b", "a".repeat(39))).as_deref(),
            Some("a".repeat(39).as_str())
        );
        for empty in ["", "   ", "\n\t", "\u{200b}\u{0}"] {
            assert_eq!(waiting_label(empty), None, "{empty:?}");
        }
        assert!(
            Session::user(&SessionId {
                provider: Provider::User,
                id: Uuid::nil()
            })
            .waiting_for
            .is_none()
        );
    }

    /* REQ-015: The costly Codex scan runs when Codex's processes or lock
    files change, when nothing was scanned yet, or after the safety
    interval; otherwise it is skipped. */
    #[test]
    fn scans_codex_only_when_needed() {
        use std::time::{Duration, SystemTime};
        let a = CodexState {
            pids: vec![10],
            locks: vec![("t.lock".into(), 0, SystemTime::UNIX_EPOCH)],
        };
        let safety = Duration::from_secs(30);
        assert!(codex_scan_due(None, &a, None, safety));
        assert!(!codex_scan_due(
            Some(&a),
            &a,
            Some(Duration::from_secs(3)),
            safety
        ));
        assert!(codex_scan_due(Some(&a), &a, Some(safety), safety));
        let more = CodexState {
            pids: vec![10, 11],
            ..a.clone()
        };
        assert!(codex_scan_due(
            Some(&a),
            &more,
            Some(Duration::from_secs(3)),
            safety
        ));
        let lock = CodexState {
            locks: vec![("u.lock".into(), 0, SystemTime::UNIX_EPOCH)],
            ..a.clone()
        };
        assert!(codex_scan_due(
            Some(&a),
            &lock,
            Some(Duration::from_secs(3)),
            safety
        ));
    }
    /* REQ-015: A-1 AC-2: a failed Codex scan keeps the last Codex sessions
    whose process lives and leaves Codex's state as scanned last, so the
    next round scans again; a failed state probe keeps them too; Claude's
    read applies in the same round; a round with no scan due lists the last
    live sessions. */
    #[cfg(unix)]
    #[test]
    fn a_failed_scan_keeps_the_last_sessions_and_scans_again() {
        let session = |n: u128, pid: u32| {
            let raw = format!(
                r#"{{"type":"session_meta","payload":{{"id":"{}","cwd":"/w/mono","source":"cli"}}}}"#,
                Uuid::from_u128(n)
            );
            parse_codex_record(&raw, pid).unwrap()
        };
        let ids = |part: &Part| -> Vec<String> {
            part.sessions()
                .unwrap()
                .iter()
                .map(|s| s.session_id.clone())
                .collect()
        };
        let state = |pid: u32| CodexState {
            pids: vec![pid],
            locks: vec![],
        };
        let mut watcher = Watcher::default();
        let due = |w: &Watcher, now: &CodexState| {
            codex_scan_due(
                w.state.as_ref(),
                now,
                w.scanned_at.map(|t| t.elapsed()),
                Watcher::SAFETY,
            )
        };
        let all = |_: u32| true;
        let first = watcher.take(
            CodexRead::Scanned(state(1), Ok(vec![session(1, 10), session(2, 20)])),
            Ok(vec![]),
            Ok(vec![]),
            &all,
        );
        assert_eq!(ids(&first.codex).len(), 2);
        assert!(!due(&watcher, &state(1)), "scanned and unchanged");

        let failed = watcher.take(
            CodexRead::Scanned(state(2), Err("Codex scan failed: timed out".into())),
            Ok(vec![session(3, 30)]),
            Ok(vec![]),
            &|pid| pid != 20,
        );
        assert!(
            matches!(&failed.codex, Part::Kept { why, .. } if why == "Codex scan failed: timed out")
        );
        assert_eq!(ids(&failed.codex), [session(1, 10).session_id]);
        assert_eq!(ids(&failed.claude), [session(3, 30).session_id]);
        assert_eq!(
            watcher.state,
            Some(state(1)),
            "the failed scan's state is not taken"
        );
        assert!(due(&watcher, &state(2)), "the next round scans again");

        let probe = watcher.take(
            CodexRead::Probe("Codex state probe failed: ps timed out".into()),
            Err("Claude session read failed: x".into()),
            Ok(vec![]),
            &all,
        );
        assert_eq!(ids(&probe.codex), [session(1, 10).session_id]);
        assert_eq!(
            ids(&probe.claude),
            [session(3, 30).session_id],
            "Claude's last read is kept"
        );
        assert_eq!(watcher.state, Some(state(1)));

        let unchanged = watcher.take(CodexRead::Unchanged, Ok(vec![]), Ok(vec![]), &|_| false);
        assert!(
            matches!(&unchanged.codex, Part::Read(s) if s.is_empty()),
            "ended processes drop out"
        );
    }
    /* REQ-001: Metadata extraction does not expose conversation contents. */
    #[test]
    fn reads_project_and_provider_from_codex_metadata() {
        let raw = r#"{"type":"session_meta","payload":{"id":"01a1d465-0b2b-76e2-ac61-2c442c669b71","cwd":"/work/mono","source":"cli","base_instructions":"private"}}"#;
        let session = parse_codex_record(raw, 123).unwrap();
        assert_eq!(session.project, "mono");
        assert_eq!(session.kind, "session");
        assert!(!serde_json::to_string(&session).unwrap().contains("private"));
    }
    /* REQ-019: The user is reachable from every project and is named plainly;
    sessions are named by name, project and host. */
    #[test]
    fn describes_the_user_and_sessions() {
        let id = SessionId {
            provider: Provider::User,
            id: Uuid::nil(),
        };
        let user = Session::user(&id);
        assert_eq!(user.session_id, id.to_string());
        assert_eq!(user.agent, Provider::User);
        assert!(user.matches_project("mono") && user.matches_project("/work/other"));
        assert_eq!(user.label(), "user");
        let remote = Session {
            host: Some("laptop-b".into()),
            ..user
        };
        assert_eq!(remote.label(), "user on laptop-b");
        let mut session = parse_codex_record(
            r#"{"type":"session_meta","payload":{"id":"01a1d465-0b2b-76e2-ac61-2c442c669b71","cwd":"/work/mono","source":"cli"}}"#,
            1,
        )
        .unwrap();
        session.name = "fixer".into();
        assert!(!session.matches_project("other"));
        assert_eq!(session.label(), "fixer (mono)");
        session.host = Some("laptop-b".into());
        assert_eq!(session.label(), "fixer (mono) on laptop-b");
    }
    /* REQ-038: A-1 AC-3, R-4: the successors of an ended session are the
    live local sessions with its name in the message's scope (its saved
    project, else the ended session's folder), never itself, a session in
    another project or on a paired laptop; a session named by its id has none. */
    #[test]
    fn finds_live_successors_by_name_in_scope() {
        let session = |id: &str, name: &str, cwd: &str| Session {
            session_id: format!("claude:{id}"),
            agent: Provider::Claude,
            project: project_name(Path::new(cwd)),
            cwd: cwd.into(),
            name: name.into(),
            status: "idle".into(),
            kind: "interactive".into(),
            host: None,
            waiting_for: None,
            restart: None,
            working_on: None,
            no_issue: false,
            pid: 1,
            client_pid: None,
            socket: None,
        };
        let ended = session("old", "dev", "/work/mono");
        let live = vec![
            session("b-new", "dev", "/work/mono"),
            session("a-new", "dev", "/work/mono"),
            session("other", "dev", "/work/elsewhere"),
            session("qa", "qa", "/work/mono"),
            Session {
                host: Some("laptop-b".into()),
                ..session("remote", "dev", "/work/mono")
            },
            session("old", "dev", "/work/mono"),
        ];
        let found = |scope| successors("claude:old", Some(&ended), scope, &live);
        assert_eq!(found(Some("mono")), ["claude:a-new", "claude:b-new"]);
        assert_eq!(found(None), ["claude:a-new", "claude:b-new"]);
        // By project name: "/work/elsewhere" is not an absolute path on Windows.
        assert_eq!(found(Some("elsewhere")), ["claude:other"]);
        assert!(found(Some("nothing")).is_empty());
        assert!(successors("claude:old", None, Some("mono"), &live).is_empty());
        let unnamed = session("old", "old", "/work/mono");
        assert!(successors("claude:old", Some(&unnamed), Some("mono"), &live).is_empty());
    }
    /* REQ-028: A session's client pid (#82), like its pid, is never on the
    wire or in sessions.json, and a listing read back has none. */
    #[test]
    fn the_client_pid_stays_off_the_wire() {
        let user = SessionId {
            provider: Provider::User,
            id: Uuid::new_v4(),
        };
        let session = Session {
            pid: 9,
            client_pid: Some(7),
            ..Session::user(&user)
        };
        let wire = serde_json::to_value(&session).unwrap();
        let keys = wire.as_object().unwrap();
        assert!(!keys.contains_key("client_pid"), "{wire}");
        assert!(!keys.contains_key("pid"), "{wire}");
        let read: Session = serde_json::from_value(wire).unwrap();
        assert_eq!(read.client_pid, None);
    }
    /* REQ-020: Each project channel has a stable user address of its own,
    named after the channel and reachable from that project. */
    #[test]
    fn names_channel_addresses() {
        let user = SessionId {
            provider: Provider::User,
            id: Uuid::new_v4(),
        };
        let mono = Session::in_channel(&user, "mono");
        assert_eq!(
            Session::in_channel(&user, "mono").session_id,
            mono.session_id
        );
        assert_ne!(
            Session::in_channel(&user, "other").session_id,
            mono.session_id
        );
        assert_ne!(mono.session_id, user.to_string());
        let id = SessionId::parse(&mono.session_id).unwrap();
        assert_eq!(id.provider, Provider::User);
        assert_eq!(mono.channel(), Some("mono"));
        assert_eq!(Session::user(&user).channel(), None);
        assert_eq!(mono.label(), "user in #mono");
        let remote = Session {
            host: Some("laptop-a".into()),
            ..mono
        };
        assert_eq!(remote.label(), "user in #mono on laptop-a");
        assert_eq!(remote.channel(), Some("mono"));
    }
}
