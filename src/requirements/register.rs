//! The register file (REQ-044): requirements as Markdown, export and import.
//! Pure, over plain values; the store adds the import's history entry.
//!
//! ```text
//! # Requirements
//!
//! - REQ-001: <first line of text>
//!   <further text lines>
//!   level: low; parent: REQ-043; status: draft; verification: test, review; issues: #6, #12
//! ```
//!
//! Continuation lines and the attribute line are both indented two spaces:
//! the attribute line is an entry's last indented line when it parses as
//! one. Export writes it whenever an attribute differs from the defaults
//! (high, approved, test, no parent, not derived), and also when the text's
//! last line would parse as one, so import never takes text for attributes.
//! `issues` (A-1, AC-27) lists the issues naming the requirement, last; it
//! is written for the reader and ignored on import, since links live on the
//! issues.
use super::{
    Level, Methods, ReqError, ReqId, Requirement, Status, check, check_text, label::Links, yes_no,
};

/// A requirement read from a register: no history (the store adds it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub id: ReqId,
    pub text: String,
    pub level: Level,
    pub parent: Option<ReqId>,
    pub derived: bool,
    pub status: Status,
    pub methods: Methods,
}
impl From<&Requirement> for Imported {
    fn from(req: &Requirement) -> Imported {
        Imported {
            id: req.id,
            text: req.text.clone(),
            level: req.level,
            parent: req.parent,
            derived: req.derived,
            status: req.status,
            methods: req.methods.clone(),
        }
    }
}

const KEYS: [&str; 6] = [
    "level",
    "parent",
    "derived",
    "status",
    "verification",
    "issues",
];
const INDENT: &str = "  ";

/// The attributes that differ from the defaults, in the register's order.
fn attributes(req: &Imported) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if req.level != Level::High {
        out.push(("level", req.level.as_str().to_owned()));
    }
    if let Some(parent) = req.parent {
        out.push(("parent", parent.to_string()));
    }
    if req.derived {
        out.push(("derived", yes_no(true).to_owned()));
    }
    if req.status != Status::Approved {
        out.push(("status", req.status.as_str().to_owned()));
    }
    if req.methods != Methods::test() {
        out.push(("verification", req.methods.to_string()));
    }
    out
}

/// A line that has the attribute line's shape: `key: value` parts joined by
/// `; `, each key known and once. Values are checked when read.
fn attribute_parts(line: &str) -> Option<Vec<(&str, &str)>> {
    let mut parts = Vec::new();
    for part in line.split("; ") {
        let (key, value) = part.split_once(": ")?;
        if !KEYS.contains(&key) || parts.iter().any(|(k, _)| *k == key) {
            return None;
        }
        parts.push((key, value));
    }
    Some(parts)
}

/// The register without links, for tests written before A-1; production
/// always exports with the links (`export_with`).
#[cfg(test)]
pub fn export(reqs: &[Requirement]) -> String {
    export_with(reqs, &Links::default())
}

/// The register text: entries in id order, one blank line between them,
/// each linked one with its issues; the same requirements and links give
/// the same bytes (AC-6, AC-27).
pub fn export_with(reqs: &[Requirement], links: &Links) -> String {
    let mut sorted: Vec<Imported> = reqs.iter().map(Imported::from).collect();
    sorted.sort_by_key(|r| r.id);
    let mut out = String::from("# Requirements\n");
    for req in &sorted {
        out.push('\n');
        let mut lines = req.text.split('\n');
        out.push_str(&format!("- {}: {}\n", req.id, lines.next().unwrap_or("")));
        let rest: Vec<&str> = lines.collect();
        for line in &rest {
            out.push_str(INDENT);
            out.push_str(line);
            out.push('\n');
        }
        let mut attrs = attributes(req);
        let issues = links.of(req.id);
        if !issues.is_empty() {
            let numbers: Vec<String> = issues.iter().map(|n| format!("#{n}")).collect();
            attrs.push(("issues", numbers.join(", ")));
        }
        if attrs.is_empty() && rest.last().is_some_and(|l| attribute_parts(l).is_some()) {
            attrs.push(("status", req.status.as_str().to_owned()));
        }
        if !attrs.is_empty() {
            let line: Vec<String> = attrs.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            out.push_str(INDENT);
            out.push_str(&line.join("; "));
            out.push('\n');
        }
    }
    out
}

/// An entry as read: its id line's text and its indented lines.
struct Entry {
    id: ReqId,
    first: String,
    indented: Vec<String>,
}

/// An error about one entry, still starting with its field.
fn in_entry(id: ReqId, error: ReqError) -> ReqError {
    match error {
        ReqError::Field { field, rule } => ReqError::Field {
            field,
            rule: format!("{rule} (in {id})"),
        },
        other => other,
    }
}

fn read_entry(entry: Entry) -> Result<Imported, ReqError> {
    let Entry {
        id,
        first,
        mut indented,
    } = entry;
    let attrs = indented
        .last()
        .and_then(|l| attribute_parts(l))
        .map(|parts| {
            parts
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect::<Vec<_>>()
        });
    if attrs.is_some() {
        indented.pop();
    }
    let mut req = Imported {
        id,
        text: String::new(),
        level: Level::High,
        parent: None,
        derived: false,
        status: Status::Approved,
        methods: Methods::test(),
    };
    for (key, value) in attrs.unwrap_or_default() {
        let read = |r: Result<(), ReqError>| r.map_err(|e| in_entry(id, e));
        match key.as_str() {
            "level" => read(Level::parse(&value).map(|v| req.level = v))?,
            "parent" => read(
                ReqId::parse(&value)
                    .map(|v| req.parent = Some(v))
                    .map_err(|_| ReqError::Field {
                        field: "parent",
                        rule: format!("{value} is not a requirement id"),
                    }),
            )?,
            "derived" => {
                req.derived = match value.as_str() {
                    "yes" => true,
                    "no" => false,
                    _ => {
                        return Err(in_entry(
                            id,
                            ReqError::Field {
                                field: "derived",
                                rule: "yes or no".to_owned(),
                            },
                        ));
                    }
                };
            }
            "status" => read(Status::parse(&value).map(|v| req.status = v))?,
            // Written for the reader; the links live on the issues (AC-27).
            "issues" => {}
            _ => read(Methods::parse(&value).map(|v| req.methods = v))?,
        }
    }
    let mut lines = vec![first];
    lines.extend(indented);
    req.text = check_text(&lines.join("\n")).map_err(|e| in_entry(id, e))?;
    Ok(req)
}

/// Requirements from a register text. An entry starts at `- REQ-NNN: ` and
/// takes the following lines indented two spaces; every other line
/// (headings, prose, blank lines) is ignored, so a hand-written register
/// imports (AC-8). Refused as a whole: a malformed id line, a duplicate id,
/// a bad attribute value, or any requirement the rules refuse (parents must
/// resolve inside the imported set).
pub fn import(text: &str) -> Result<Vec<Imported>, ReqError> {
    let out = read(text)?;
    // The rules over the whole set: parents resolve inside it.
    let all: Vec<Requirement> = out
        .iter()
        .map(|r| Requirement {
            id: r.id,
            text: r.text.clone(),
            level: r.level,
            parent: r.parent,
            derived: r.derived,
            status: r.status,
            methods: r.methods.clone(),
            history: Vec::new(),
        })
        .collect();
    for req in &all {
        check(req, &all).map_err(|e| in_entry(req.id, e))?;
    }
    Ok(out)
}

/// The entries of a register text as written: refused only for a malformed
/// id line, a duplicate id or a bad attribute value. The rules over the set
/// (parents) are not applied: the trace reports them as gaps (G-5).
pub fn read(text: &str) -> Result<Vec<Imported>, ReqError> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut open = false;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix("- REQ-") {
            let (number, first) =
                rest.split_once(": ")
                    .unwrap_or_else(|| match rest.strip_suffix(':') {
                        Some(number) => (number, ""),
                        None => (rest, ""),
                    });
            let id = ReqId::parse(&format!("REQ-{number}"))?;
            entries.push(Entry {
                id,
                first: first.to_owned(),
                indented: Vec::new(),
            });
            open = true;
        } else if open && let Some(indented) = line.strip_prefix(INDENT) {
            if let Some(entry) = entries.last_mut() {
                entry.indented.push(indented.to_owned());
            }
        } else {
            open = false;
        }
    }
    let mut out: Vec<Imported> = Vec::with_capacity(entries.len());
    for entry in entries {
        let req = read_entry(entry)?;
        if out.iter().any(|other| other.id == req.id) {
            return Err(ReqError::Field {
                field: "id",
                rule: format!("{} appears twice", req.id),
            });
        }
        out.push(req);
    }
    Ok(out)
}
