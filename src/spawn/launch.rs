//! Restarting a session the bridge started (REQ-049): what the bridge
//! keeps of a start (the launch record, `launches.json`), the arguments of
//! a resume, the restarting window and the refusals. Pure.
use super::Agent;
use crate::protocol::Chosen;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
use uuid::Uuid;

/// What a session was started with, kept by session id from the moment the
/// session is seen (L-1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchRecord {
    pub agent: Agent,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Chosen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Chosen>,
    pub by_user: bool,
    /// The start's own extra flags (empty when only the Run tab's apply).
    #[serde(default)]
    pub flags: String,
    pub cwd: PathBuf,
    pub name: String,
    /// The first prompt as launched (or as last re-sent).
    pub prompt: String,
    /// When the session was last seen (Unix seconds).
    pub last_seen: u64,
    /// The pid of the session's own terminal client, for a Codex session
    /// on the user's app server (#82); set only on unix, where the launch
    /// process execs the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_pid: Option<u32>,
    /// When the bridge closed the session (Unix seconds), for a session
    /// whose thread its app server keeps loaded after the close (#82).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_at: Option<u64>,
}

/// `launches.json`: launch records by session id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launches {
    #[serde(default)]
    pub sessions: BTreeMap<String, LaunchRecord>,
}
/// Records are dropped this long after their session was last seen.
pub const KEEP_SECONDS: u64 = 30 * 24 * 60 * 60;
/// `last_seen` is refreshed at most this often.
pub const SEEN_EVERY: u64 = 60 * 60;
impl Launches {
    /// Without records last seen before `now - KEEP_SECONDS`.
    pub fn pruned(&self, now: u64) -> Launches {
        Launches {
            sessions: self
                .sessions
                .iter()
                .filter(|(_, r)| now.saturating_sub(r.last_seen) < KEEP_SECONDS)
                .map(|(id, r)| (id.clone(), r.clone()))
                .collect(),
        }
    }
    /// The records with `live` sessions' `last_seen` set to `now` when it
    /// is older than [`SEEN_EVERY`]; `None` when nothing needs saving.
    pub fn seen(&self, live: &[String], now: u64) -> Option<Launches> {
        let mut next = self.pruned(now);
        let mut changed = next.sessions.len() != self.sessions.len();
        for id in live {
            if let Some(record) = next.sessions.get_mut(id)
                && now.saturating_sub(record.last_seen) >= SEEN_EVERY
            {
                record.last_seen = now;
                changed = true;
            }
        }
        changed.then_some(next)
    }
}

/// The record after a restart's new client claimed its launch as `pid`
/// (#82): a record that names a client takes the new one, and is no longer
/// closed; a record without one (a session that is not a Codex client of
/// the app server) never gains one here. A restart keeps the old client pid
/// in the record until this claim (restart.rs copies the record), so it
/// still says the session is a client; [`live_client`] hides it once that
/// process ended. `None` when nothing changes.
pub fn reclaimed(record: &LaunchRecord, pid: u32) -> Option<LaunchRecord> {
    let next = LaunchRecord {
        client_pid: Some(pid),
        closed_at: None,
        ..record.clone()
    };
    (record.client_pid.is_some() && next != *record).then_some(next)
}
/// A live session's own client pid (#82): its record's, while that process
/// is alive.
pub fn live_client(record: Option<&LaunchRecord>, alive: impl Fn(u32) -> bool) -> Option<u32> {
    record?.client_pid.filter(|pid| alive(*pid))
}

/// The record marked as closed by the bridge at `at`, or unmarked with
/// `None` (#82 B-5). Pure.
pub fn marked_closed(record: &LaunchRecord, at: Option<u64>) -> LaunchRecord {
    LaunchRecord {
        closed_at: at,
        ..record.clone()
    }
}

/// Of the closed records (#82 B-5, OQ-2): the sessions still discovered,
/// which stay hidden, because the app server keeps a closed thread loaded;
/// and those that a real scan of their agent (`scanned`, by session id) no
/// longer found, whose mark ends, so a thread resumed later by hand is
/// listed again. A part kept from the last round after a failed read ends
/// no mark: it is built from what was listed, which leaves hidden sessions
/// out. Pure.
pub fn hidden_closed(
    launches: &Launches,
    discovered: &std::collections::BTreeSet<&str>,
    scanned: &dyn Fn(&str) -> bool,
) -> (std::collections::BTreeSet<String>, Vec<String>) {
    let mut hidden = std::collections::BTreeSet::new();
    let mut ended = Vec::new();
    for (id, record) in &launches.sessions {
        if record.closed_at.is_some() {
            if discovered.contains(id.as_str()) {
                hidden.insert(id.clone());
            } else if scanned(id) {
                ended.push(id.clone());
            }
        }
    }
    (hidden, ended)
}

/// Interpreters that may run the Codex program as a script (`node` for the
/// npm install): `ps` then shows them as the first word.
const INTERPRETERS: [&str; 6] = ["node", "sh", "bash", "zsh", "python", "python3"];
/// Whether `line` (a process's `ps` arguments) is the Codex client that
/// resumes `thread` (#82, B-6 as amended): the program (`program`'s file
/// name) is the first word, or the second after a listed interpreter; the
/// subcommand, the next word, is `resume` (so `app-server` never is); the
/// first uuid after it is `thread`, so a uuid in the prompt never counts.
/// The prompt is part of the line and may name the app server, so the line
/// is not searched for words. Two cases only refuse, never match wrongly: a
/// flag value that is a uuid before the thread, and a program or interpreter
/// path with spaces (`ps` shows no word boundaries). Pure.
pub fn is_client_of(line: &str, program: &std::path::Path, thread: &Uuid) -> bool {
    let file = |word: &str| {
        std::path::Path::new(word)
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
    };
    let Some(program) = program.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let words: Vec<&str> = line.split_whitespace().collect();
    let at = match words.first().and_then(|w| file(w)) {
        Some(first) if first == program => 1,
        Some(first) if INTERPRETERS.contains(&first.as_str()) => {
            if words.get(1).and_then(|w| file(w)).as_deref() != Some(program) {
                return false;
            }
            2
        }
        _ => return false,
    };
    if words.get(at) != Some(&"resume") {
        return false;
    }
    words[at + 1..]
        .iter()
        .find_map(|w| Uuid::parse_str(w).ok())
        .is_some_and(|first| first == *thread)
}

/// Which conversation a launch continues.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "agent", rename_all = "snake_case")]
pub enum Resume {
    Claude { session: Uuid, name: String },
    Codex { thread: Uuid },
    Antigravity { conversation: Uuid },
}
impl Resume {
    /// The session id the continued conversation keeps.
    pub fn session_id(&self) -> String {
        match self {
            Self::Claude { session, .. } => format!("claude:{session}"),
            Self::Codex { thread } => format!("codex:{thread}"),
            Self::Antigravity { conversation } => format!("antigravity:{conversation}"),
        }
    }
}

/// A launch that continues a conversation (REQ-049): which one, and the
/// first prompt only when the user re-sends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeLaunch {
    pub resume: Resume,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// `codex resume` spells the bypass in full and has no `--yolo`
/// (codex-cli 0.172.0); every other run argument it takes as is.
pub fn codex_resume_args(run_args: &[String]) -> Vec<String> {
    run_args
        .iter()
        .map(|a| match a.as_str() {
            "--yolo" => "--dangerously-bypass-approvals-and-sandbox".to_owned(),
            other => other.to_owned(),
        })
        .collect()
}

/// The agent's arguments for a resume (AC-1): Claude `run_args --resume
/// <id> -n <name> [prompt]`, Codex `resume <run_args> <thread> [prompt]`.
/// An argument vector: nothing of it is ever put in a shell or AppleScript
/// text (REQ-028).
pub fn resume_argv(resume: &Resume, run_args: &[String], prompt: Option<&str>) -> Vec<String> {
    let mut argv = Vec::new();
    match resume {
        Resume::Claude { session, name } => {
            argv.extend(run_args.iter().cloned());
            argv.extend(["--resume".to_owned(), session.to_string()]);
            argv.extend(["-n".to_owned(), name.clone()]);
        }
        Resume::Codex { thread } => {
            argv.push("resume".to_owned());
            argv.extend(codex_resume_args(run_args));
            argv.push(thread.to_string());
        }
        Resume::Antigravity { conversation } => {
            argv.extend(run_args.iter().cloned());
            argv.extend(["--conversation".to_owned(), conversation.to_string()]);
            if let Some(prompt) = prompt {
                argv.extend(["-i".to_owned(), prompt.to_owned()]);
            }
            return argv;
        }
    }
    argv.extend(prompt.map(str::to_owned));
    argv
}

/// Why a session cannot be restarted (P-1, R-2): the page shows the text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RestartRefusal {
    #[error(
        "No launch record: this session was started before restarts existed, or not by the bridge, so its start arguments are not known."
    )]
    NoRecord,
    #[error("{0} shares its process with other sessions; restart it in its terminal")]
    SharedProcess(String),
    #[error("{0} runs in the shared Codex app server; restart it in its terminal")]
    AppServer(String),
    /// A Codex session of the app server whose recorded client is not its
    /// own any more (#82).
    #[error("{0} has no Codex client of its own any more; restart it in its terminal")]
    NoClient(String),
    #[error("{name} is on {host}; restart it there")]
    Paired { name: String, host: String },
    #[error("{0} is not live on this laptop")]
    NotLive(String),
    #[error("{0} restarted or changed since the dialog opened: reload")]
    Stale(String),
    #[error("{0} did not exit within 10 s; nothing else was changed")]
    DidNotExit(String),
    /// REQ-057: the same text as a refused close.
    #[error(transparent)]
    HoldsRoot(#[from] super::stop::HoldsRoot),
}

/// Whether a listed local session can be restarted, from what a listing
/// knows cheaply (P-1): a launch record and a process of its own. The
/// app-server check needs the command line and runs only for a restart.
pub fn listed_restart(
    name: &str,
    has_record: bool,
    shared_pid: bool,
) -> Result<(), RestartRefusal> {
    if !has_record {
        return Err(RestartRefusal::NoRecord);
    }
    if shared_pid {
        return Err(RestartRefusal::SharedProcess(name.to_owned()));
    }
    Ok(())
}

/// The process a listed session is back under after a restart (#82, B-4):
/// a session whose record names a client is back only under a live client
/// of its own (`client_pid`), never the app server's pid, which differs from
/// every ended client; any other session under its own process. Pure.
pub fn back_pid(record: Option<&LaunchRecord>, pid: u32, client_pid: Option<u32>) -> Option<u32> {
    if record.is_some_and(|r| r.client_pid.is_some()) {
        client_pid
    } else {
        Some(pid)
    }
}

/// Whether a restart that did not come back is still told (REQ-049 M-2):
/// `client` says its record names a Codex client of the app server, `back`
/// is its own process if it was discovered this round (`Some(None)`: listed
/// without one), `scanned` whether its agent was really read this round.
/// A Codex session of the app server stays marked until it is back under a
/// client of its own or a real scan no longer finds its thread, never by
/// time: the app server keeps its thread loaded, so a timeout would make it
/// live again with no window (#82, root's decision). Any other session is
/// told until it is listed again, for [`FAILED_SHOWN_SECS`]. Pure.
pub fn failed_kept(
    client: bool,
    back: Option<Option<u32>>,
    scanned: bool,
    at: u64,
    now: u64,
) -> bool {
    match (client, back) {
        (true, Some(own)) => own.is_none(),
        (true, None) => !scanned,
        (false, Some(_)) => false,
        (false, None) => now < at + FAILED_SHOWN_SECS,
    }
}

/// The listed restart view of a session that holds root (REQ-057, N-4):
/// marked, refused with the one text, never offered. Pure.
pub fn root_view(name: &str) -> crate::discovery::RestartView {
    crate::discovery::RestartView {
        ok: None,
        refused: Some(RestartRefusal::from(super::stop::HoldsRoot(name.to_owned())).to_string()),
        holds_root: Some(true),
    }
}

/// How long a restarting session is away, not ended (M-1): the claim window.
pub const RESTART_WINDOW_SECS: u64 = 120;

/// Whether a session that is not live is restarting at `now` (M-1, M-2):
/// within its window it is away and its messages wait; after it, it has
/// ended as REQ-038 says. Pure.
pub fn restarting(until: Option<u64>, now: u64) -> bool {
    until.is_some_and(|until| now < until)
}

/// Why ending a session for its restart failed (R-4, D-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopFailure {
    /// It ignored SIGTERM for 10 s.
    DidNotExit,
    /// Signalling or watching it failed, with the cause.
    Other(String),
}

/// What a restart whose stop failed says, saying "nothing else was
/// changed" once: still running, it was not restarted; ended anyway, it
/// did not restart. Pure.
pub fn stop_failure_text(name: &str, still_alive: bool, failure: &StopFailure) -> String {
    match (still_alive, failure) {
        (true, StopFailure::DidNotExit) => RestartRefusal::DidNotExit(name.to_owned()).to_string(),
        (true, StopFailure::Other(cause)) => {
            format!("{name} was not restarted; nothing else was changed: {cause}")
        }
        (false, StopFailure::DidNotExit) => format!("{name} ended and did not restart"),
        (false, StopFailure::Other(cause)) => format!("{name} ended and did not restart: {cause}"),
    }
}

/// How long the page is told that a restart did not come back (M-2).
pub const FAILED_SHOWN_SECS: u64 = 600;
/// The listed status of a session whose restart did not come back (M-2).
pub const DID_NOT_COME_BACK: &str = "did not come back";

/// The model or effort a restart picks: `given` when the dialog gives one
/// (`""` is no pick: the role's default, else the agent's); absent, the
/// record's value only when it was picked at the start. A value that came
/// from the old role's defaults is left to the role the session restarts
/// with. Pure.
pub fn restart_pick(given: Option<String>, recorded: Option<&Chosen>) -> Option<String> {
    match given {
        Some(value) if value.is_empty() => None,
        Some(value) => Some(value),
        None => recorded
            .filter(|c| c.source == crate::spawn::choice::Source::Spawn)
            .map(|c| c.value.clone()),
    }
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
