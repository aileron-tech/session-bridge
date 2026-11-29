//! The team snapshot from the user's template (REQ-031 A-1):
//! `report-templates/team-snapshot.md` with the bridge's placeholders.
//! The provenance line stays the bridge's; parts the bridge cannot fill
//! are left out; values are escaped and never expanded. Pure.
use super::{SNAPSHOT, TeamRow, cell, last_text};

/// The largest template the bridge reads (R-7).
pub const TEMPLATE_MAX: usize = 16 * 1024;

/// Placeholders with a value anywhere (R-3).
const PART: [&str; 3] = ["project", "live", "waiting"];
/// Placeholders with a value in the row line only (R-3).
const ROW: [&str; 8] = [
    "session",
    "role",
    "agent",
    "host",
    "state",
    "usage",
    "last",
    "working_on",
];

/// Why a template is not used, so the built-in layout is (R-7, AC-7).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("it is larger than 16 KiB")]
    TooLarge,
    #[error("it is not UTF-8")]
    NotUtf8,
    #[error("line {0} has a {{ without its }}")]
    Unclosed(usize),
    #[error("it has no row line (a table row after the header and separator rows)")]
    NoRow,
    #[error("its row line holds {{{0}}}, which the bridge does not fill")]
    RowPlaceholder(String),
    #[error("its fixed text alone exceeds the message limit")]
    Overflow,
}

/// A checked template: the lines around its row line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// Parts before the row table's part.
    before: Vec<Vec<String>>,
    /// Lines of the row table's part above the table (a heading).
    lead: Vec<String>,
    /// The table's header and separator rows.
    header: Vec<String>,
    row: String,
    /// The table's lines after the row line, and the parts after the table.
    after_rows: Vec<String>,
    after: Vec<Vec<String>>,
}

/// The `{name}` placeholders of `text`, in order.
fn placeholders(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let tail = &rest[open + 1..];
        match tail.find('}') {
            Some(close) => {
                out.push(&tail[..close]);
                rest = &tail[close + 1..];
            }
            None => break,
        }
    }
    out
}
/// A `{` with no `}` before the next `{` or the end of its line.
fn unclosed(line: &str) -> bool {
    let mut open = false;
    for c in line.chars() {
        match c {
            '{' if open => return true,
            '{' => open = true,
            '}' => open = false,
            _ => {}
        }
    }
    open
}
fn is_table(line: &str) -> bool {
    line.trim_start().starts_with('|')
}
fn is_separator(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('|')
        && line.contains('-')
        && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

/// A session's name without its project prefix: the project's short name
/// (as started sessions are named) or the project's name (R-3).
fn session_name<'a>(name: &'a str, short: &str, project: &str) -> &'a str {
    [short, project]
        .iter()
        .find_map(|p| name.strip_prefix(&format!("{p}-")))
        .unwrap_or(name)
}

/// Reads and checks a template (R-4, R-7).
pub fn parse(bytes: &[u8]) -> Result<Template, TemplateError> {
    if bytes.len() > TEMPLATE_MAX {
        return Err(TemplateError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| TemplateError::NotUtf8)?;
    if let Some(n) = text.lines().position(unclosed) {
        return Err(TemplateError::Unclosed(n + 1));
    }
    // Parts: blocks of lines between blank lines.
    let mut parts: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line.trim_end().to_owned());
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    let found = parts.iter().enumerate().find_map(|(p, lines)| {
        (0..lines.len().saturating_sub(2))
            .find(|&i| {
                is_table(&lines[i]) && is_separator(&lines[i + 1]) && is_table(&lines[i + 2])
            })
            .map(|i| (p, i))
    });
    let Some((p, i)) = found else {
        return Err(TemplateError::NoRow);
    };
    let lines = &parts[p];
    let row = lines[i + 2].clone();
    if let Some(name) = placeholders(&row)
        .into_iter()
        .find(|n| !ROW.contains(n) && !PART.contains(n))
    {
        return Err(TemplateError::RowPlaceholder(name.to_owned()));
    }
    Ok(Template {
        before: parts[..p].to_vec(),
        lead: lines[..i].to_vec(),
        header: lines[i..i + 2].to_vec(),
        row,
        after_rows: lines[i + 3..].to_vec(),
        after: parts[p + 1..].to_vec(),
    })
}

/// A value as a template shows it, escaped as the built-in table's cells
/// are (R-6): one line, `|` escaped, its length limit, `-` when empty. It is
/// never read as a placeholder: `fill` makes one pass and never scans a
/// value again.
fn value(text: &str, limit: usize) -> String {
    cell(text, limit)
}

/// Fills the placeholders of `text` in one pass: each `{name}` with
/// `fill(name)`; a value is never scanned again.
fn fill(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 1..];
        let Some(close) = tail.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &tail[..close];
        match lookup(name) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &tail[close + 1..];
    }
    out.push_str(rest);
    out
}

/// A part outside the row table: kept, filled, when every placeholder it
/// holds has a value there (R-5).
fn part(lines: &[String], lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let text = lines.join("\n");
    placeholders(&text)
        .iter()
        .all(|n| PART.contains(n))
        .then(|| fill(&text, lookup))
}

/// The names a snapshot is for: the project, and its short name, which
/// the names of sessions the bridge started begin with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names<'a> {
    pub project: &'a str,
    pub short: &'a str,
}

/// `message` with the snapshot of the project from `template` after it,
/// within `limit` bytes: rows that do not fit are left out and counted
/// (R-8). The provenance line is the bridge's (R-2).
pub fn render(
    template: &Template,
    message: &str,
    names: Names,
    rows: &[TeamRow],
    now: u64,
    limit: usize,
) -> Result<String, TemplateError> {
    let Names { project, short } = names;
    let live = rows.len().to_string();
    let waiting = rows
        .iter()
        .filter(|r| r.waiting_for.is_some())
        .count()
        .to_string();
    let shared = |name: &str| -> Option<String> {
        match name {
            "project" => Some(value(project, 60)),
            "live" => Some(live.clone()),
            "waiting" => Some(waiting.clone()),
            _ => None,
        }
    };
    let kept = |parts: &[Vec<String>]| -> Vec<String> {
        parts.iter().filter_map(|p| part(p, &shared)).collect()
    };
    let mut before = kept(&template.before);
    let header = template.header.join("\n");
    // A heading right above the table stays attached to it, when it can be filled.
    let table = match (!template.lead.is_empty())
        .then(|| part(&template.lead, &shared))
        .flatten()
    {
        Some(lead) => format!("{lead}\n{header}"),
        None => header,
    };
    before.push(table);
    let after_rows: Vec<String> = template
        .after_rows
        .iter()
        .filter(|l| placeholders(l).iter().all(|n| PART.contains(n)))
        .map(|l| fill(l, &shared))
        .collect();
    let after = kept(&template.after);
    let head = format!(
        "{}\n\n---\n\n{SNAPSHOT}, #{project} at send time:\n\n{}",
        message.trim_end(),
        before.join("\n\n")
    );
    let tail = {
        let mut tail = String::new();
        for line in &after_rows {
            tail.push('\n');
            tail.push_str(line);
        }
        for part in &after {
            tail.push_str("\n\n");
            tail.push_str(part);
        }
        tail
    };
    let row_line = |r: &TeamRow| {
        fill(&template.row, &|name: &str| {
            let text = match name {
                "session" => value(session_name(&r.name, short, project), 60),
                "role" => value(r.role.as_deref().unwrap_or(""), 40),
                "agent" => value(&r.agent, 20),
                "host" => value(&r.host, 40),
                "state" => value(
                    &r.waiting_for
                        .as_ref()
                        .map(|w| format!("waiting for you: {w}"))
                        .unwrap_or_else(|| r.status.clone()),
                    80,
                ),
                "usage" => value(r.usage.as_deref().unwrap_or(""), 80),
                "last" => value(&last_text(r, now), 30),
                "working_on" => value(r.working_on.as_deref().unwrap_or(""), 80),
                other => return shared(other),
            };
            Some(text)
        })
    };
    let empty = fill(&template.row, &|name: &str| {
        if ROW.contains(&name) {
            Some("-".into())
        } else {
            shared(name)
        }
    });
    if head.len() + 1 + empty.len() + tail.len() > limit {
        return Err(TemplateError::Overflow);
    }
    let mut out = head;
    for (i, r) in rows.iter().enumerate() {
        let line = row_line(r);
        let left = rows.len() - i - 1;
        let note = |n: usize| format!("\n\n({n} more sessions left out)");
        let reserve = if left > 0 { note(left).len() } else { 0 };
        if out.len() + 1 + line.len() + reserve + tail.len() > limit {
            let note = note(rows.len() - i);
            if out.len() + note.len() + tail.len() <= limit {
                out.push_str(&tail);
                out.push_str(&note);
            } else {
                out.push_str(&tail);
            }
            return Ok(out);
        }
        out.push('\n');
        out.push_str(&line);
    }
    if rows.is_empty() {
        out.push('\n');
        out.push_str(&empty);
    }
    out.push_str(&tail);
    Ok(out)
}
