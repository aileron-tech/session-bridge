//! Requirements of a project (REQ-044): ids, levels, statuses, verification
//! methods, and the rules a create or update must pass, with one history
//! entry per change. Pure: no I/O and no clock (callers pass `at`); the
//! store applies a checked requirement in one transaction.
pub mod register;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The longest text or note, in characters.
pub const TEXT_MAX: usize = 4000;

/// A requirement id, `REQ-` and at least 3 digits. Only the canonical form
/// parses (`REQ-001`, not `REQ-0001`), so parse and display round-trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ReqId(pub u32);
impl ReqId {
    pub fn parse(text: &str) -> Result<ReqId, ReqError> {
        let bad = || ReqError::Id(text.to_owned());
        let digits = text.strip_prefix("REQ-").ok_or_else(bad)?;
        let canonical = digits.len() >= 3
            && digits.bytes().all(|b| b.is_ascii_digit())
            && (digits.len() == 3 || !digits.starts_with('0'));
        if !canonical {
            return Err(bad());
        }
        digits.parse().map(ReqId).map_err(|_| bad())
    }
}
impl std::fmt::Display for ReqId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "REQ-{:03}", self.0)
    }
}
impl TryFrom<String> for ReqId {
    type Error = ReqError;
    fn try_from(text: String) -> Result<ReqId, ReqError> {
        ReqId::parse(&text)
    }
}
impl From<ReqId> for String {
    fn from(id: ReqId) -> String {
        id.to_string()
    }
}

/// A high-level requirement, or a low-level one under a high-level parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    High,
    Low,
}
impl Level {
    pub const ALL: [Level; 2] = [Level::High, Level::Low];
    pub fn as_str(self) -> &'static str {
        match self {
            Level::High => "high",
            Level::Low => "low",
        }
    }
    pub fn parse(text: &str) -> Result<Level, ReqError> {
        Level::ALL
            .into_iter()
            .find(|l| l.as_str() == text)
            .ok_or_else(|| field("level", "one of high, low"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Draft,
    Approved,
    Deprecated,
}
impl Status {
    pub const ALL: [Status; 3] = [Status::Draft, Status::Approved, Status::Deprecated];
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Draft => "draft",
            Status::Approved => "approved",
            Status::Deprecated => "deprecated",
        }
    }
    pub fn parse(text: &str) -> Result<Status, ReqError> {
        Status::ALL
            .into_iter()
            .find(|s| s.as_str() == text)
            .ok_or_else(|| field("status", "one of draft, approved, deprecated"))
    }
}

/// How a requirement is verified (DO-178C's test, review, analysis).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Test,
    Review,
    Analysis,
}
impl Method {
    pub const ALL: [Method; 3] = [Method::Test, Method::Review, Method::Analysis];
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Test => "test",
            Method::Review => "review",
            Method::Analysis => "analysis",
        }
    }
    pub fn parse(text: &str) -> Result<Method, ReqError> {
        Method::ALL
            .into_iter()
            .find(|m| m.as_str() == text)
            .ok_or_else(methods_error)
    }
}
fn methods_error() -> ReqError {
    field("verification", "one or more of test, review, analysis")
}

/// A non-empty set of methods, in test, review, analysis order.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Vec<Method>", into = "Vec<Method>")]
pub struct Methods(Vec<Method>);
impl Methods {
    pub fn new(methods: impl IntoIterator<Item = Method>) -> Result<Methods, ReqError> {
        let mut all: Vec<Method> = methods.into_iter().collect();
        all.sort();
        all.dedup();
        if all.is_empty() {
            return Err(methods_error());
        }
        Ok(Methods(all))
    }
    /// `test, review`.
    pub fn parse(text: &str) -> Result<Methods, ReqError> {
        Methods::new(
            text.split(',')
                .map(|m| Method::parse(m.trim()))
                .collect::<Result<Vec<_>, _>>()?,
        )
    }
    pub fn test() -> Methods {
        Methods(vec![Method::Test])
    }
    pub fn as_slice(&self) -> &[Method] {
        &self.0
    }
    pub fn contains(&self, method: Method) -> bool {
        self.0.contains(&method)
    }
}
impl std::fmt::Display for Methods {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.0.iter().map(|m| m.as_str()).collect();
        f.write_str(&names.join(", "))
    }
}
impl TryFrom<Vec<Method>> for Methods {
    type Error = ReqError;
    fn try_from(methods: Vec<Method>) -> Result<Methods, ReqError> {
        Methods::new(methods)
    }
}
impl From<Methods> for Vec<Method> {
    fn from(methods: Methods) -> Vec<Method> {
        methods.0
    }
}

/// Who changed a requirement: the user on the admin page, a session by name,
/// or a `requirements import` of a file (never an issue's writer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub enum Who {
    User,
    Session(String),
    Import(String),
}

/// A field a history entry names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Text,
    Level,
    Parent,
    Derived,
    Status,
    Verification,
}

/// A field's value before and after, in display form (`REQ-043`,
/// `test, review`, `yes`/`no`); `None` where it had none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldChange {
    pub field: Field,
    pub old: Option<String>,
    pub new: Option<String>,
}

/// One appended history entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub who: Who,
    pub at: u64,
    pub fields: Vec<FieldChange>,
    pub note: String,
}

/// A requirement as stored, with its history oldest first. Whether it is
/// implemented or verified is not stored: the trace says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    pub id: ReqId,
    pub text: String,
    pub level: Level,
    pub parent: Option<ReqId>,
    pub derived: bool,
    pub status: Status,
    pub methods: Methods,
    pub history: Vec<Change>,
}
impl Requirement {
    /// The version an edit carries: the history length.
    pub fn version(&self) -> usize {
        self.history.len()
    }
    fn value(&self, field: Field) -> Option<String> {
        match field {
            Field::Text => Some(self.text.clone()),
            Field::Level => Some(self.level.as_str().to_owned()),
            Field::Parent => self.parent.map(|p| p.to_string()),
            Field::Derived => Some(yes_no(self.derived).to_owned()),
            Field::Status => Some(self.status.as_str().to_owned()),
            Field::Verification => Some(self.methods.to_string()),
        }
    }
}
const FIELDS: [Field; 6] = [
    Field::Text,
    Field::Level,
    Field::Parent,
    Field::Derived,
    Field::Status,
    Field::Verification,
];
pub fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// A new requirement; the status defaults to draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub text: String,
    pub level: Level,
    pub parent: Option<ReqId>,
    pub derived: bool,
    pub status: Option<Status>,
    pub methods: Methods,
    pub note: String,
}

/// An update: each `Some` replaces that field; `clear_parent` removes the
/// parent (with `derived`, or before a level change to high).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    pub text: Option<String>,
    pub level: Option<Level>,
    pub parent: Option<ReqId>,
    pub clear_parent: bool,
    pub derived: Option<bool>,
    pub status: Option<Status>,
    pub methods: Option<Methods>,
    pub note: String,
}

/// Why a change is refused. Each text starts with the field it is about
/// (AC-3); callers show it as it is.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReqError {
    #[error("{field}: {rule}")]
    Field { field: &'static str, rule: String },
    #[error("id: {0} is not a requirement id")]
    Id(String),
    #[error("{0} not found")]
    NotFound(ReqId),
    #[error("nothing to change")]
    NothingToChange,
}
fn field(field: &'static str, rule: impl Into<String>) -> ReqError {
    ReqError::Field {
        field,
        rule: rule.into(),
    }
}

/// Unicode format characters (general category Cf), as issues' text rule.
fn is_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}
/// Line breaks (`\n`) only: every other control or format character,
/// `\r` and `\t` included, is refused.
fn check_chars(name: &'static str, text: &str) -> Result<(), ReqError> {
    if text
        .chars()
        .any(|c| c != '\n' && (c.is_control() || is_format(c)))
    {
        return Err(field(
            name,
            "no control or format characters except line breaks",
        ));
    }
    Ok(())
}
/// A requirement's text: 1..4000 characters, stored trimmed.
pub fn check_text(text: &str) -> Result<String, ReqError> {
    check_chars("text", text)?;
    let trimmed = text.trim();
    let n = trimmed.chars().count();
    if n == 0 || n > TEXT_MAX {
        return Err(field("text", format!("1 to {TEXT_MAX} characters")));
    }
    Ok(trimmed.to_owned())
}
/// A history note: 0..4000 characters, the text's character rule.
pub fn check_note(note: &str) -> Result<(), ReqError> {
    check_chars("note", note)?;
    if note.chars().count() > TEXT_MAX {
        return Err(field("note", format!("at most {TEXT_MAX} characters")));
    }
    Ok(())
}

/// Checks a requirement against the project's others (`existing` may hold
/// an older state of the same id): the level, parent and derived rules.
pub fn check(req: &Requirement, existing: &[Requirement]) -> Result<(), ReqError> {
    check_text(&req.text)?;
    match req.level {
        Level::High => {
            if req.parent.is_some() {
                return Err(field("parent", "a high-level requirement has no parent"));
            }
            if req.derived {
                return Err(field("derived", "only a low-level requirement is derived"));
            }
        }
        Level::Low => {
            if existing
                .iter()
                .any(|other| other.id != req.id && other.parent == Some(req.id))
            {
                return Err(field("level", format!("{} has low-level children", req.id)));
            }
            match (req.parent, req.derived) {
                (None, false) | (Some(_), true) => {
                    return Err(field(
                        "parent",
                        "a low-level requirement needs a high-level parent or derived",
                    ));
                }
                (Some(parent), false) => {
                    let found = existing
                        .iter()
                        .find(|other| other.id == parent && other.id != req.id)
                        .ok_or_else(|| field("parent", format!("{parent} does not exist")))?;
                    if found.level != Level::High {
                        return Err(field("parent", format!("{parent} is not high level")));
                    }
                }
                (None, true) => {}
            }
        }
    }
    Ok(())
}

/// The next id: the highest so far plus one, deprecated included (AC-2).
pub fn next_id(existing: &[Requirement]) -> ReqId {
    ReqId(existing.iter().map(|r| r.id.0).max().unwrap_or(0) + 1)
}

/// A new requirement with its first history entry listing every field it
/// sets (AC-2, AC-4). Never changes its inputs.
pub fn create(
    existing: &[Requirement],
    draft: Draft,
    who: Who,
    at: u64,
) -> Result<Requirement, ReqError> {
    check_note(&draft.note)?;
    let mut req = Requirement {
        id: next_id(existing),
        text: check_text(&draft.text)?,
        level: draft.level,
        parent: draft.parent,
        derived: draft.derived,
        status: draft.status.unwrap_or(Status::Draft),
        methods: draft.methods,
        history: Vec::new(),
    };
    check(&req, existing)?;
    let fields = FIELDS
        .into_iter()
        .filter_map(|f| {
            req.value(f).map(|new| FieldChange {
                field: f,
                old: None,
                new: Some(new),
            })
        })
        .collect();
    req.history.push(Change {
        who,
        at,
        fields,
        note: draft.note,
    });
    Ok(req)
}

/// The requirement after `patch`, with one history entry listing only the
/// fields that changed (AC-4); a patch that changes nothing is refused.
pub fn update(
    req: &Requirement,
    patch: Patch,
    who: Who,
    at: u64,
    existing: &[Requirement],
) -> Result<Requirement, ReqError> {
    check_note(&patch.note)?;
    let mut next = req.clone();
    if let Some(text) = &patch.text {
        next.text = check_text(text)?;
    }
    if let Some(level) = patch.level {
        next.level = level;
    }
    if patch.clear_parent {
        next.parent = None;
    }
    if let Some(parent) = patch.parent {
        next.parent = Some(parent);
    }
    if let Some(derived) = patch.derived {
        next.derived = derived;
    }
    if let Some(status) = patch.status {
        next.status = status;
    }
    if let Some(methods) = patch.methods {
        next.methods = methods;
    }
    let fields: Vec<FieldChange> = FIELDS
        .into_iter()
        .filter_map(|f| {
            let (old, new) = (req.value(f), next.value(f));
            (old != new).then_some(FieldChange { field: f, old, new })
        })
        .collect();
    if fields.is_empty() {
        return Err(ReqError::NothingToChange);
    }
    check(&next, existing)?;
    next.history.push(Change {
        who,
        at,
        fields,
        note: patch.note,
    });
    Ok(next)
}

#[cfg(test)]
#[path = "requirements_tests.rs"]
mod tests;
