//! A project's issue workflow (REQ-048): its states, the transitions
//! between them and the guard of each. REQ-043's states, moves and exit
//! checks are the default workflow. Pure: no I/O.
use serde::{Deserialize, Serialize};

/// The ids of the default workflow's states (REQ-043).
pub mod states {
    pub const DEFINED: &str = "defined";
    pub const IN_PROGRESS: &str = "in-progress";
    pub const REVIEW: &str = "review";
    pub const FIX: &str = "fix";
    pub const QA: &str = "qa";
    pub const RELEASED: &str = "released";
    pub const CLOSED: &str = "closed";
}

/// A state's id: `[a-z][a-z0-9-]{0,31}`. Kept on issues and in their
/// history; never renamed (its label is).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StateId(String);
impl StateId {
    pub const MAX: usize = 32;
    /// The id `text` names, when it is a valid id.
    pub fn parse(text: &str) -> Option<StateId> {
        let mut chars = text.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && text.len() <= Self::MAX;
        valid.then(|| StateId(text.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for StateId {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        StateId::parse(&text)
            .ok_or_else(|| format!("state id {text:?}: a-z, then up to 31 of a-z, 0-9 and -"))
    }
}
impl From<StateId> for String {
    fn from(id: StateId) -> String {
        id.0
    }
}
impl std::fmt::Display for StateId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A review or QA result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    NotPass,
}
impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::NotPass => "not_pass",
        }
    }
    pub fn parse(text: &str) -> Option<Verdict> {
        [Verdict::Pass, Verdict::NotPass]
            .into_iter()
            .find(|v| v.as_str() == text)
    }
}

/// One state of a workflow. Whether it is final is derived: it has no
/// outgoing transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateDef {
    pub id: StateId,
    pub label: String,
    /// New issues are created in the start state.
    #[serde(default)]
    pub start: bool,
    /// Open issues are listed by default and keep blocker marks.
    pub open: bool,
}

/// Where a transition starts: one state, or every open state but its
/// target (`*open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Source {
    State(StateId),
    AnyOpen,
}
impl Source {
    pub const ANY_OPEN: &str = "*open";
}
impl TryFrom<String> for Source {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text == Source::ANY_OPEN {
            Ok(Source::AnyOpen)
        } else {
            StateId::try_from(text).map(Source::State)
        }
    }
}
impl From<Source> for String {
    fn from(source: Source) -> String {
        match source {
            Source::State(id) => id.into(),
            Source::AnyOpen => Source::ANY_OPEN.to_owned(),
        }
    }
}

/// How a move's note is asked for and named in a refusal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteLabel {
    #[default]
    Note,
    Reason,
}
impl NoteLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            NoteLabel::Note => "note",
            NoteLabel::Reason => "reason",
        }
    }
}

/// What a move along a transition needs besides its note.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Guard {
    pub note_label: NoteLabel,
    pub result: Option<Verdict>,
    pub evidence: bool,
    pub commit: bool,
    pub criteria: bool,
    pub owner: bool,
    pub not_owner: bool,
    /// The moving session holds one of these roles; empty means any.
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub from: Source,
    pub to: StateId,
    #[serde(default)]
    pub guard: Guard,
}

/// A project's workflow: its states in board order and its transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    pub states: Vec<StateDef>,
    pub transitions: Vec<Transition>,
}

impl Workflow {
    pub fn state(&self, id: &StateId) -> Option<&StateDef> {
        self.states.iter().find(|s| &s.id == id)
    }
    /// The state new issues start in (the first marked start).
    pub fn start(&self) -> Option<&StateId> {
        self.states.iter().find(|s| s.start).map(|s| &s.id)
    }
    pub fn is_open(&self, id: &StateId) -> bool {
        self.state(id).is_some_and(|s| s.open)
    }
    /// Whether `transition` leads out of `from`. `*open` covers every open
    /// state but its own target.
    fn leaves(&self, transition: &Transition, from: &StateId) -> bool {
        match &transition.from {
            Source::State(id) => id == from,
            Source::AnyOpen => self.is_open(from) && &transition.to != from,
        }
    }
    /// The moves out of `from` with their guards, in transition order; an
    /// explicit transition wins over `*open` for the same pair.
    pub fn targets(&self, from: &StateId) -> Vec<(&StateId, &Guard)> {
        let mut out: Vec<(&StateId, &Guard)> = Vec::new();
        for t in self.transitions.iter().filter(|t| self.leaves(t, from)) {
            let explicit = matches!(t.from, Source::State(_));
            match out.iter().position(|(to, _)| *to == &t.to) {
                Some(i) if explicit => out[i] = (&t.to, &t.guard),
                Some(_) => {}
                None => out.push((&t.to, &t.guard)),
            }
        }
        out
    }
    /// The guard of the move `from -> to`, when the workflow allows it.
    pub fn guard(&self, from: &StateId, to: &StateId) -> Option<&Guard> {
        self.targets(from)
            .into_iter()
            .find(|(t, _)| *t == to)
            .map(|(_, g)| g)
    }
    /// A final state has no move out of it.
    pub fn is_final(&self, id: &StateId) -> bool {
        self.targets(id).is_empty()
    }
}

fn id(text: &str) -> StateId {
    StateId(text.to_owned())
}

/// REQ-043's states, moves and exit checks.
pub fn default_workflow() -> Workflow {
    use states::*;
    let state = |text: &str, label: &str, start: bool, open: bool| StateDef {
        id: id(text),
        label: label.to_owned(),
        start,
        open,
    };
    let from = |text: &str| Source::State(id(text));
    let move_to = |from: Source, to: &str, guard: Guard| Transition {
        from,
        to: id(to),
        guard,
    };
    let pass = Guard {
        result: Some(Verdict::Pass),
        evidence: true,
        ..Guard::default()
    };
    let not_pass = || Guard {
        result: Some(Verdict::NotPass),
        ..Guard::default()
    };
    let reason = || Guard {
        note_label: NoteLabel::Reason,
        ..Guard::default()
    };
    Workflow {
        states: vec![
            state(DEFINED, "Defined", true, true),
            state(IN_PROGRESS, "In progress", false, true),
            state(REVIEW, "Review", false, true),
            state(FIX, "Fix", false, true),
            state(QA, "QA", false, true),
            state(RELEASED, "Released", false, false),
            state(CLOSED, "Closed", false, false),
        ],
        transitions: vec![
            move_to(
                from(DEFINED),
                IN_PROGRESS,
                Guard {
                    criteria: true,
                    owner: true,
                    ..Guard::default()
                },
            ),
            move_to(from(IN_PROGRESS), REVIEW, Guard::default()),
            move_to(
                from(REVIEW),
                QA,
                Guard {
                    not_owner: true,
                    ..pass.clone()
                },
            ),
            move_to(from(REVIEW), FIX, not_pass()),
            move_to(from(FIX), REVIEW, Guard::default()),
            move_to(
                from(QA),
                RELEASED,
                Guard {
                    commit: true,
                    ..pass
                },
            ),
            move_to(from(QA), FIX, not_pass()),
            move_to(from(RELEASED), FIX, not_pass()),
            move_to(Source::AnyOpen, CLOSED, reason()),
            move_to(from(RELEASED), CLOSED, reason()),
        ],
    }
}
