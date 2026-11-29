//! The trace report as text, Markdown or CSV (REQ-044 AC-16). Pure; the
//! same trace gives the same bytes. Markdown and CSV hold the same rows:
//! one per gap found, then one per requirement.
use super::{Finding, Gap, Mode, Row, Trace};
use crate::requirements::{Method, ReqId, label::label};

/// The report's format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Markdown,
    Csv,
}
impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Text => "text",
            Format::Markdown => "md",
            Format::Csv => "csv",
        }
    }
    pub fn parse(text: &str) -> Option<Format> {
        match text {
            "text" => Some(Format::Text),
            "md" => Some(Format::Markdown),
            "csv" => Some(Format::Csv),
            _ => None,
        }
    }
}

/// The report's first line: the mode and, in annotation mode, why.
pub fn mode_line(mode: &Mode) -> String {
    match mode {
        Mode::Graph => "Trace in graph mode.".to_owned(),
        Mode::Annotation { reason } => format!("Trace in annotation mode: {reason}."),
    }
}

pub fn render(trace: &Trace, format: Format) -> String {
    match format {
        Format::Text => text(trace),
        Format::Markdown => markdown(trace),
        Format::Csv => csv(trace),
    }
}

fn place(file: &str, line: u32) -> String {
    format!("{file}:{line}")
}
fn places(list: &[(String, u32)]) -> String {
    list.iter()
        .map(|(f, l)| place(f, *l))
        .collect::<Vec<_>>()
        .join(", ")
}
fn finding_where(f: &Finding) -> String {
    match (&f.file, f.line) {
        (Some(file), Some(line)) => place(file, line),
        (Some(file), None) => file.clone(),
        _ => String::new(),
    }
}
fn verification(row: &Row) -> String {
    row.methods
        .iter()
        .map(|m| match m {
            Method::Test => "test".to_owned(),
            other => format!("{} (manual)", other.as_str()),
        })
        .collect::<Vec<_>>()
        .join(", ")
}
fn parent(row: &Row) -> String {
    match (row.parent, row.derived) {
        (Some(p), _) => p.to_string(),
        (None, true) => "derived".to_owned(),
        (None, false) => String::new(),
    }
}
fn issues(row: &Row) -> String {
    row.issues
        .iter()
        .map(|n| format!("#{n}"))
        .collect::<Vec<_>>()
        .join(", ")
}
/// A requirement's label (A-1, AC-30): its id and the issues naming it.
fn row_label(row: &Row) -> String {
    label(row.id, &row.issues.iter().copied().collect())
}
/// The label of `id` as the matrix has it; the bare id when it has no row.
fn id_label(trace: &Trace, id: ReqId) -> String {
    trace
        .rows
        .iter()
        .find(|r| r.id == id)
        .map(row_label)
        .unwrap_or_else(|| id.to_string())
}
fn gaps(list: &[Gap]) -> String {
    list.iter().map(|g| g.code()).collect::<Vec<_>>().join(", ")
}

/// The summary under the mode line: what is not checked, the counts.
fn summary(trace: &Trace) -> Vec<String> {
    let mut out = vec![mode_line(&trace.mode)];
    if !trace.issues_available {
        out.push("G-6, G-7 and G-8 not checked: issues not available.".to_owned());
    }
    let tests: usize = trace.rows.iter().map(|r| r.tests.len()).sum();
    let code: usize = trace.rows.iter().map(|r| r.code.len()).sum();
    out.push(format!(
        "{} requirements, {tests} test references, {code} code references.",
        trace.rows.len()
    ));
    let counts: Vec<String> = trace
        .counts()
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(g, n)| format!("{} {n}", g.code()))
        .collect();
    out.push(if counts.is_empty() {
        "Gaps: none.".to_owned()
    } else {
        format!("Gaps: {}.", counts.join(", "))
    });
    out
}

fn text(trace: &Trace) -> String {
    let mut out = summary(trace);
    if !trace.findings.is_empty() {
        out.push(String::new());
        for f in &trace.findings {
            let subject = match (f.id, finding_where(f)) {
                (Some(id), w) if w.is_empty() => id_label(trace, id),
                (Some(id), w) => format!("{} at {w}", id_label(trace, id)),
                (None, w) => w,
            };
            out.push(format!("{} {subject}: {}", f.gap.code(), f.detail));
        }
    }
    out.push(String::new());
    for row in &trace.rows {
        let mut line = format!(
            "{} {} {} [{}]",
            row_label(row),
            row.level.as_str(),
            row.status.as_str(),
            verification(row)
        );
        let parent = parent(row);
        if !parent.is_empty() {
            line.push_str(&format!(" parent {parent}"));
        }
        for (label, value) in [
            ("tests", places(&row.tests)),
            ("code", places(&row.code)),
            ("issues", issues(row)),
            ("gaps", gaps(&row.gaps)),
        ] {
            if !value.is_empty() {
                line.push_str(&format!("; {label}: {value}"));
            }
        }
        out.push(line);
    }
    out.join("\n") + "\n"
}

/// The cells of the two kinds of rows, in the shared column order. The
/// id stays a column of its own, a stable key; the label sits beside it.
const COLUMNS: [&str; 13] = [
    "record",
    "requirement",
    "label",
    "gap",
    "where",
    "detail",
    "level",
    "status",
    "parent",
    "verification",
    "tests",
    "code",
    "issues",
];
fn records(trace: &Trace) -> Vec<[String; 13]> {
    let mut out = Vec::new();
    for f in &trace.findings {
        out.push([
            "gap".to_owned(),
            f.id.map(|i| i.to_string()).unwrap_or_default(),
            f.id.map(|i| id_label(trace, i)).unwrap_or_default(),
            f.gap.code().to_owned(),
            finding_where(f),
            f.detail.clone(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ]);
    }
    for row in &trace.rows {
        out.push([
            "requirement".to_owned(),
            row.id.to_string(),
            row_label(row),
            gaps(&row.gaps),
            String::new(),
            String::new(),
            row.level.as_str().to_owned(),
            row.status.as_str().to_owned(),
            parent(row),
            verification(row),
            places(&row.tests),
            places(&row.code),
            issues(row),
        ]);
    }
    out
}

fn markdown(trace: &Trace) -> String {
    let cell = |s: &str| s.replace('|', "\\|").replace(['\r', '\n'], " ");
    let mut out = vec!["# Trace".to_owned(), String::new()];
    out.extend(summary(trace));
    out.push(String::new());
    out.push(format!("| {} |", COLUMNS.join(" | ")));
    out.push(format!("|{}", "---|".repeat(COLUMNS.len())));
    for record in records(trace) {
        let cells: Vec<String> = record.iter().map(|c| cell(c)).collect();
        out.push(format!("| {} |", cells.join(" | ")));
    }
    out.join("\n") + "\n"
}

fn csv(trace: &Trace) -> String {
    let field = |s: &str| {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.to_owned()
        }
    };
    let mut out = vec![COLUMNS.join(",")];
    for record in records(trace) {
        let fields: Vec<String> = record.iter().map(|c| field(c)).collect();
        out.push(fields.join(","));
    }
    out.join("\n") + "\n"
}
