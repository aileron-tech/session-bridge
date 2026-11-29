//! Release cards (REQ-052): the kinds of issue, a release's version and
//! its fixed states. Pure.
use super::{IssueError, StateId};
use serde::{Deserialize, Serialize};

/// What an issue is: an ordinary issue, or a release card. Set at creation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Issue,
    Release,
}
impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Issue => "issue",
            Kind::Release => "release",
        }
    }
    pub fn parse(text: &str) -> Result<Kind, IssueError> {
        [Kind::Issue, Kind::Release]
            .into_iter()
            .find(|k| k.as_str() == text)
            .ok_or(IssueError::Field {
                field: "kind",
                limit: "issue or release".into(),
            })
    }
    pub fn is_issue(&self) -> bool {
        *self == Kind::Issue
    }
}

/// A release's version: 1 to 40 of letters, digits and `. - + _`, starting
/// with a letter or digit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(String);
impl Version {
    pub const MAX: usize = 40;
    pub fn parse(text: &str) -> Result<Version, IssueError> {
        let well_formed = (1..=Self::MAX).contains(&text.chars().count())
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c));
        if well_formed {
            Ok(Version(text.to_owned()))
        } else {
            Err(IssueError::Field {
                field: "version",
                limit: format!(
                    "1 to {} letters, digits and . - + _, starting with a letter or digit",
                    Self::MAX
                ),
            })
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Version {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Version::parse(&text).map_err(|e| e.to_string())
    }
}
impl From<Version> for String {
    fn from(version: Version) -> String {
        version.0
    }
}
impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A release card's state: fixed, never the project's workflow (D-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseState {
    Planning,
    Frozen,
    Released,
    Closed,
}
impl ReleaseState {
    pub const ALL: [ReleaseState; 4] = [
        ReleaseState::Planning,
        ReleaseState::Frozen,
        ReleaseState::Released,
        ReleaseState::Closed,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            ReleaseState::Planning => "planning",
            ReleaseState::Frozen => "frozen",
            ReleaseState::Released => "released",
            ReleaseState::Closed => "closed",
        }
    }
    pub fn id(self) -> StateId {
        StateId::parse(self.as_str()).expect("release state ids are valid")
    }
    pub fn of(id: &StateId) -> Option<ReleaseState> {
        Self::ALL.into_iter().find(|s| s.as_str() == id.as_str())
    }
    pub fn is_final(self) -> bool {
        matches!(self, ReleaseState::Released | ReleaseState::Closed)
    }
    /// The moves out of this state (the table of release moves).
    pub fn targets(self) -> &'static [ReleaseState] {
        match self {
            ReleaseState::Planning => &[ReleaseState::Frozen, ReleaseState::Closed],
            ReleaseState::Frozen => &[
                ReleaseState::Planning,
                ReleaseState::Released,
                ReleaseState::Closed,
            ],
            ReleaseState::Released | ReleaseState::Closed => &[],
        }
    }
    /// What a move into this state needs besides its note.
    pub fn needs(self, from: ReleaseState) -> Vec<String> {
        let words: &[&str] = match (from, self) {
            (ReleaseState::Frozen, ReleaseState::Planning) | (_, ReleaseState::Closed) => {
                &["reason"]
            }
            (_, ReleaseState::Released) => &["result PASS", "evidence", "commit"],
            _ => &[],
        };
        words.iter().map(|w| (*w).to_owned()).collect()
    }
}
