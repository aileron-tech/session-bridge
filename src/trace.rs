//! The requirements trace (REQ-044, Trace rules): which tests and code name
//! each requirement, and the gaps G-1..G-9, in the style of DO-178C
//! traceability. This module, `scan` and `report` are pure: the caller lists
//! the tracked files, reads them, and hands in the requirements, the issues
//! and whether the committed register differs from the store. Same input,
//! same output. `files` reads a project (git and the file system), `cli`
//! runs the command.
use crate::requirements::{Level, Method, ReqId, Status, register::Imported};
use std::collections::{BTreeMap, BTreeSet};

pub mod cli;
pub mod files;
pub mod report;
pub mod scan;

/// Where a requirement id is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefKind {
    /// An annotation of a test.
    Test,
    /// Any other mention in a tracked non-Markdown file.
    Code,
}

/// One mention of a requirement id in a tracked file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Reference {
    pub file: String,
    pub line: u32,
    pub id: ReqId,
    pub kind: RefKind,
}

/// A test with no requirement annotation (G-2).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TestSite {
    pub file: String,
    pub line: u32,
    pub name: String,
}

/// What the scan of the tracked files found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    pub refs: Vec<Reference>,
    pub unannotated: Vec<TestSite>,
}
impl Scan {
    /// The scans of several files as one, in file then line order.
    pub fn merge(scans: impl IntoIterator<Item = Scan>) -> Scan {
        let mut all = Scan::default();
        for scan in scans {
            all.refs.extend(scan.refs);
            all.unannotated.extend(scan.unannotated);
        }
        all.refs.sort();
        all.unannotated.sort();
        all
    }
}

/// An issue as the trace needs it: its number, workflow state id and the
/// requirement ids it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueRef {
    pub number: u32,
    pub state: String,
    pub requirements: Vec<String>,
}

/// The gaps of the trace rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Gap {
    G1,
    G2,
    G3,
    G4,
    G5,
    G6,
    G7,
    G8,
    G9,
}
impl Gap {
    pub const ALL: [Gap; 9] = [
        Gap::G1,
        Gap::G2,
        Gap::G3,
        Gap::G4,
        Gap::G5,
        Gap::G6,
        Gap::G7,
        Gap::G8,
        Gap::G9,
    ];
    pub fn code(self) -> &'static str {
        match self {
            Gap::G1 => "G-1",
            Gap::G2 => "G-2",
            Gap::G3 => "G-3",
            Gap::G4 => "G-4",
            Gap::G5 => "G-5",
            Gap::G6 => "G-6",
            Gap::G7 => "G-7",
            Gap::G8 => "G-8",
            Gap::G9 => "G-9",
        }
    }
    pub fn parse(text: &str) -> Option<Gap> {
        Gap::ALL.into_iter().find(|g| g.code() == text)
    }
}

/// One gap found, with where it is and why, in words.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub gap: Gap,
    pub id: Option<ReqId>,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub detail: String,
}

/// How the trace was made: with the code graph, or from annotations only
/// and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    Graph,
    Annotation { reason: String },
}

/// What the trace reads besides the scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub requirements: Vec<Imported>,
    pub scan: Scan,
    /// The project's issues; none with `--register` (CI): G-6 and G-7 are
    /// skipped and the report says "issues not available".
    pub issues: Option<Vec<IssueRef>>,
    /// Whether the committed `docs/requirements.md` differs from an export
    /// of the store; none when there is no store or no such file (G-8).
    pub register_differs: Option<bool>,
}

/// One requirement's line of the matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: ReqId,
    pub level: Level,
    pub status: Status,
    pub parent: Option<ReqId>,
    pub derived: bool,
    pub methods: Vec<Method>,
    pub tests: Vec<(String, u32)>,
    pub code: Vec<(String, u32)>,
    pub issues: Vec<u32>,
    pub gaps: Vec<Gap>,
}

/// The trace: the mode, the matrix by id, and the gaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    pub mode: Mode,
    pub issues_available: bool,
    pub rows: Vec<Row>,
    pub findings: Vec<Finding>,
}
impl Trace {
    /// The number of findings per gap, every gap listed.
    pub fn counts(&self) -> BTreeMap<Gap, usize> {
        let mut counts: BTreeMap<Gap, usize> = Gap::ALL.into_iter().map(|g| (g, 0)).collect();
        for finding in &self.findings {
            *counts.entry(finding.gap).or_default() += 1;
        }
        counts
    }
    /// Whether `--check` fails: any gap (G-9 is only ever found in graph
    /// mode).
    pub fn fails(&self) -> bool {
        !self.findings.is_empty()
    }
}

/// The trace of `input`. Drafts are listed but raise no gap; review and
/// analysis are manual and raise none.
pub fn build(input: &Input, mode: Mode) -> Trace {
    let known: BTreeMap<ReqId, &Imported> = input.requirements.iter().map(|r| (r.id, r)).collect();
    let mut tests: BTreeMap<ReqId, Vec<(String, u32)>> = BTreeMap::new();
    let mut code: BTreeMap<ReqId, Vec<(String, u32)>> = BTreeMap::new();
    let mut findings = Vec::new();
    for r in &input.scan.refs {
        let place = (r.file.clone(), r.line);
        match r.kind {
            RefKind::Test => tests.entry(r.id).or_default().push(place),
            RefKind::Code => code.entry(r.id).or_default().push(place),
        }
        let at = |gap, detail: String| Finding {
            gap,
            id: Some(r.id),
            file: Some(r.file.clone()),
            line: Some(r.line),
            detail,
        };
        match known.get(&r.id) {
            None => findings.push(at(Gap::G3, format!("{} is not a requirement", r.id))),
            Some(req) if req.status == Status::Deprecated => {
                findings.push(at(Gap::G4, format!("{} is deprecated", r.id)))
            }
            Some(_) => {}
        }
    }
    for site in &input.scan.unannotated {
        findings.push(Finding {
            gap: Gap::G2,
            id: None,
            file: Some(site.file.clone()),
            line: Some(site.line),
            detail: format!("test {} names no requirement", site.name),
        });
    }
    let mut named: BTreeMap<ReqId, BTreeSet<u32>> = BTreeMap::new();
    for issue in input.issues.iter().flatten() {
        for id in issue
            .requirements
            .iter()
            .filter_map(|t| ReqId::parse(t).ok())
        {
            named.entry(id).or_default().insert(issue.number);
        }
    }
    let mut rows = Vec::new();
    for req in &input.requirements {
        let id = req.id;
        let has_test = tests.contains_key(&id);
        let mut own = Vec::new();
        if req.status != Status::Draft {
            let approved = req.status == Status::Approved;
            if approved && req.methods.contains(Method::Test) && !has_test {
                own.push((
                    Gap::G1,
                    "approved and verified by test, but no test names it".to_owned(),
                ));
            }
            if req.level == Level::Low && !req.derived {
                let parent = req.parent.and_then(|p| known.get(&p));
                match (req.parent, parent) {
                    (None, _) => own.push((
                        Gap::G5,
                        "low level without a parent and not derived".to_owned(),
                    )),
                    (Some(p), None) => {
                        own.push((Gap::G5, format!("its parent {p} does not exist")))
                    }
                    (Some(p), Some(parent)) if parent.level != Level::High => {
                        own.push((Gap::G5, format!("its parent {p} is not high level")))
                    }
                    _ => {}
                }
            }
            if approved && input.issues.is_some() && !named.contains_key(&id) {
                own.push((Gap::G6, "approved, but no issue names it".to_owned()));
            }
        }
        for (gap, detail) in &own {
            findings.push(Finding {
                gap: *gap,
                id: Some(id),
                file: None,
                line: None,
                detail: detail.clone(),
            });
        }
        rows.push(Row {
            id,
            level: req.level,
            status: req.status,
            parent: req.parent,
            derived: req.derived,
            methods: req.methods.as_slice().to_vec(),
            tests: tests.get(&id).cloned().unwrap_or_default(),
            code: code.get(&id).cloned().unwrap_or_default(),
            issues: named
                .get(&id)
                .map(|n| n.iter().copied().collect())
                .unwrap_or_default(),
            gaps: Vec::new(),
        });
    }
    for issue in input
        .issues
        .iter()
        .flatten()
        .filter(|i| i.state == "released")
    {
        for id in issue
            .requirements
            .iter()
            .filter_map(|t| ReqId::parse(t).ok())
        {
            let live = known.get(&id).is_some_and(|r| r.status != Status::Draft);
            if live && !tests.contains_key(&id) {
                findings.push(Finding {
                    gap: Gap::G7,
                    id: Some(id),
                    file: None,
                    line: None,
                    detail: format!(
                        "released issue #{} names it, but no test does",
                        issue.number
                    ),
                });
            }
        }
    }
    if input.register_differs == Some(true) {
        findings.push(Finding {
            gap: Gap::G8,
            id: None,
            file: Some("docs/requirements.md".into()),
            line: None,
            detail: "the committed register differs from an export of the store".into(),
        });
    }
    findings.sort();
    findings.dedup();
    rows.sort_by_key(|r| r.id);
    // A row's gaps: every finding naming it, its references' G-4 included.
    for row in &mut rows {
        let gaps: BTreeSet<Gap> = findings
            .iter()
            .filter(|f| f.id == Some(row.id))
            .map(|f| f.gap)
            .collect();
        row.gaps = gaps.into_iter().collect();
    }
    Trace {
        mode,
        issues_available: input.issues.is_some(),
        rows,
        findings,
    }
}

#[cfg(test)]
#[path = "trace_tests.rs"]
mod tests;
