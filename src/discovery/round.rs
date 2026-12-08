//! One discovery round, per agent (REQ-015 A-1, #78): what each agent's read
//! gave, what is kept when it fails, and what is worth a log line. Pure.
use super::Session;
use crate::domain::Provider;

/// One agent's part of a round (D-1..D-3).
#[derive(Debug, Clone)]
pub enum Part {
    /// Read this round.
    Read(Vec<Session>),
    /// The read failed: the sessions of the last read whose process lives.
    Kept { sessions: Vec<Session>, why: String },
    /// The read failed and nothing was read before.
    Unknown { why: String },
}
impl Part {
    /// The sessions this part lists, when the agent is known.
    pub fn sessions(&self) -> Option<&[Session]> {
        match self {
            Part::Read(sessions) | Part::Kept { sessions, .. } => Some(sessions.as_slice()),
            Part::Unknown { .. } => None,
        }
    }
    /// Why the read failed, if it did.
    pub fn why(&self) -> Option<&str> {
        match self {
            Part::Read(_) => None,
            Part::Kept { why, .. } | Part::Unknown { why } => Some(why),
        }
    }
}

/// A round: Codex's, Claude's, and Antigravity's parts.
#[derive(Debug, Clone)]
pub struct Round {
    pub codex: Part,
    pub claude: Part,
    pub antigravity: Part,
}
impl Round {
    /// All parts' sessions, sorted by project and id, each id once.
    pub fn sessions(&self) -> Vec<Session> {
        let mut sessions: Vec<Session> = [&self.codex, &self.claude, &self.antigravity]
            .into_iter()
            .filter_map(Part::sessions)
            .flatten()
            .cloned()
            .collect();
        sessions.sort_by(|a, b| (&a.project, &a.session_id).cmp(&(&b.project, &b.session_id)));
        sessions.dedup_by(|a, b| a.session_id == b.session_id);
        sessions
    }
    /// The part of `agent`; None for an agent discovery does not read.
    pub fn part(&self, agent: &Provider) -> Option<&Part> {
        match agent {
            Provider::Codex => Some(&self.codex),
            Provider::Claude => Some(&self.claude),
            Provider::Antigravity => Some(&self.antigravity),
            Provider::User | Provider::Bridge => None,
        }
    }
    /// Whether `agent`'s sessions are known this round: read, or kept.
    pub fn read(&self, agent: &Provider) -> bool {
        self.part(agent).is_some_and(|p| p.sessions().is_some())
    }
    /// Whether `agent`'s part was read this round, not kept from the last
    /// one after a failed read: only such a part says what is gone.
    pub fn scanned(&self, agent: &Provider) -> bool {
        matches!(self.part(agent), Some(Part::Read(_)))
    }
    /// Whether any agent's sessions are known this round.
    pub fn any_read(&self) -> bool {
        self.read(&Provider::Codex)
            || self.read(&Provider::Claude)
            || self.read(&Provider::Antigravity)
    }
    /// The round with each failed part keeping `latest`'s sessions whose
    /// process is `alive`: the latest the bridge took in, which a refresh may
    /// have made newer than the reader's own (REQ-015 A-1, #78). A read
    /// stands, an empty one too; an agent `latest` lacks keeps its part.
    pub fn retain(self, latest: &Last, alive: &dyn Fn(u32) -> bool) -> Round {
        let part = |part: Part, latest: Option<&[Session]>| match (part, latest) {
            (Part::Kept { why, .. } | Part::Unknown { why }, Some(latest)) => {
                settle(Err(why), Some(latest), alive)
            }
            (part, _) => part,
        };
        Round {
            codex: part(self.codex, latest.codex.as_deref()),
            claude: part(self.claude, latest.claude.as_deref()),
            antigravity: part(self.antigravity, latest.antigravity.as_deref()),
        }
    }
    /// The first failure's reason, Codex's first.
    pub fn why(&self) -> Option<&str> {
        self.codex
            .why()
            .or(self.claude.why())
            .or(self.antigravity.why())
    }
}

/// The last sessions per agent; None before the agent's first read.
#[derive(Debug, Clone, Default)]
pub struct Last {
    pub codex: Option<Vec<Session>>,
    pub claude: Option<Vec<Session>>,
    pub antigravity: Option<Vec<Session>>,
}
impl Last {
    /// Remembers what `round` listed per agent; an unknown part leaves the
    /// agent as it was.
    pub fn update(&mut self, round: &Round) {
        if let Some(sessions) = round.codex.sessions() {
            self.codex = Some(sessions.to_vec());
        }
        if let Some(sessions) = round.claude.sessions() {
            self.claude = Some(sessions.to_vec());
        }
        if let Some(sessions) = round.antigravity.sessions() {
            self.antigravity = Some(sessions.to_vec());
        }
    }
}

/// One agent's part from its read and its last sessions: a failed read
/// keeps the last sessions whose process is `alive` (D-1..D-3).
pub fn settle(
    read: Result<Vec<Session>, String>,
    last: Option<&[Session]>,
    alive: &dyn Fn(u32) -> bool,
) -> Part {
    match (read, last) {
        (Ok(sessions), _) => Part::Read(sessions),
        (Err(why), Some(last)) => Part::Kept {
            sessions: last.iter().filter(|s| alive(s.pid)).cloned().collect(),
            why,
        },
        (Err(why), None) => Part::Unknown { why },
    }
}

/// Which agents' sessions were read since the start (REQ-050, #78 F-2):
/// only then does an absent local session of that agent count as ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Discovered {
    pub codex: bool,
    pub claude: bool,
    pub antigravity: bool,
}
impl Discovered {
    /// Whether `agent` was read; any other provider once any was, as
    /// the single flag before.
    pub fn has(&self, agent: &Provider) -> bool {
        match agent {
            Provider::Codex => self.codex,
            Provider::Claude => self.claude,
            Provider::Antigravity => self.antigravity,
            Provider::User | Provider::Bridge => self.codex || self.claude || self.antigravity,
        }
    }
    /// Takes in the agents `round` read (or kept).
    pub fn take(&mut self, round: &Round) {
        self.codex |= round.read(&Provider::Codex);
        self.claude |= round.read(&Provider::Claude);
        self.antigravity |= round.read(&Provider::Antigravity);
    }
}

/// What discovery has logged per agent (D-5): the failure noted last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reports {
    codex: Option<String>,
    claude: Option<String>,
    antigravity: Option<String>,
}
impl Reports {
    /// The line to log for `agent`'s part, if any: a failure whose reason
    /// differs from the one noted last, or one recovery line on the first
    /// read after a failure.
    pub fn note(&mut self, agent: &Provider, part: &Part) -> Option<String> {
        let (noted, name, last) = match agent {
            Provider::Codex => (&mut self.codex, "Codex", "scan"),
            Provider::Claude => (&mut self.claude, "Claude", "read"),
            Provider::Antigravity => (&mut self.antigravity, "Antigravity", "scan"),
            Provider::User | Provider::Bridge => return None,
        };
        let why = match part {
            Part::Read(_) => return noted.take().map(|_| format!("{name} discovery recovered")),
            Part::Kept { why, .. } | Part::Unknown { why } => why,
        };
        if noted.as_deref() == Some(why.as_str()) {
            return None;
        }
        *noted = Some(why.clone());
        Some(match part {
            Part::Kept { sessions, .. } => format!(
                "{why}; keeping {} {name} sessions from the last {last}",
                sessions.len()
            ),
            _ => format!("{why}; no {name} sessions known yet"),
        })
    }
}

#[cfg(test)]
#[path = "round_tests.rs"]
mod tests;
