use super::report::{Format, render};
use super::scan::{ids, scan_file};
use super::*;
use crate::requirements::Methods;
use proptest::prelude::*;

fn req(n: u32, level: Level, status: Status, parent: Option<u32>, methods: &[Method]) -> Imported {
    Imported {
        id: ReqId(n),
        text: format!("Requirement {n}"),
        level,
        parent: parent.map(ReqId),
        derived: false,
        status,
        methods: Methods::new(methods.iter().copied()).unwrap(),
    }
}
fn kinds(scan: &Scan) -> Vec<(u32, u32, RefKind)> {
    scan.refs.iter().map(|r| (r.line, r.id.0, r.kind)).collect()
}
fn annotation() -> Mode {
    Mode::Annotation {
        reason: "wingbox not installed".into(),
    }
}

/* REQ-044: Trace rules: an id is REQ- and at least 3 digits standing alone;
longer words and two digits are not ids. */
#[test]
fn ids_stand_alone() {
    let found = ids("REQ-044 (REQ-001), REQ-1234; XREQ-002 REQ-01 REQ-003a REQ-004:");
    assert_eq!(found, [ReqId(44), ReqId(1), ReqId(1234), ReqId(4)]);
}

/* REQ-044: AC-15: a comment before #[tokio::test] with #[ignore] between is
a test reference; the same comment before a plain function is a code
reference; a test with no annotation is a G-2 site; an id inside a string
literal (line 22) is no reference at all. */
#[test]
fn rust_tests_are_classified() {
    let text = "\
/* REQ-010: sends arrive */
#[tokio::test(flavor = \"multi_thread\")]
#[ignore]
async fn sends_arrive() {}

/* REQ-011: not a test */
fn helper() {}

#[test]
/* REQ-012, REQ-013: after the attribute */
fn after_attribute() {}

#[test]
fn bare() {}

// REQ-014: a line comment is not an annotation
#[test]
fn line_comment() {}

#[cfg(test)]
mod tests {}
let x = \"REQ-015\";
";
    let scan = scan_file("src/a.rs", text);
    assert_eq!(
        kinds(&scan),
        [
            (1, 10, RefKind::Test),
            (6, 11, RefKind::Code),
            (10, 12, RefKind::Test),
            (10, 13, RefKind::Test),
            (16, 14, RefKind::Code),
        ]
    );
    let sites: Vec<(u32, &str)> = scan
        .unannotated
        .iter()
        .map(|s| (s.line, s.name.as_str()))
        .collect();
    assert_eq!(sites, [(14, "bare"), (18, "line_comment")]);
}

/* REQ-044: AC-30: a label (`REQ-051 #6`) is no reference: a test annotated
only with a label is a G-2 site; an id beside a label still counts. */
#[test]
fn a_label_is_no_reference() {
    assert_eq!(
        ids("REQ-051 #6 #12 and REQ-007, REQ-008 #"),
        [ReqId(7), ReqId(8)]
    );
    let text = "\
/* REQ-051 #6: labelled only */
#[test]
fn labelled() {}

/* REQ-052, REQ-051 #6: one id, one label */
#[test]
fn mixed() {}
";
    let scan = scan_file("tests/a.rs", text);
    assert_eq!(kinds(&scan), [(5, 52, RefKind::Test)]);
    let sites: Vec<&str> = scan.unannotated.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sites, ["labelled"]);
}

/* REQ-044: Trace rules, qa domains: a member `<name>: async (ctx) =>` is a
test, annotated by a comment directly before it or inside its body before
its first step (the forms of qa/domains/asking.ts, chats.ts and cron.ts); a
file header is a code reference. */
#[test]
fn qa_domain_members_are_tests() {
    let text = "\
// Sessions waiting for their user (REQ-042): the header.
export const asking: Domain = {
  actions: {
    /** A DM: header badge and terminal hint. */
    dm: async (ctx) => {
      /* REQ-042: the admin page marks a waiting session */
      const s = await ctx.step(\"a session\", () => waiting(ctx));
      // REQ-043: after the first step, not an annotation
    },

    /* REQ-019: messages read in the order they were sent. */
    \"dm.order\": async (ctx) => {
      const name = ctx.uid(\"ord\");
    },
    /** Edit changes the message in place. */
    edit: async (ctx) => {
      await ctx.step(\"x\", () => go());
    },
  },
};
";
    let scan = scan_file("qa/domains/asking.ts", text);
    assert_eq!(
        kinds(&scan),
        [
            (1, 42, RefKind::Code),
            (6, 42, RefKind::Test),
            (8, 43, RefKind::Code),
            (11, 19, RefKind::Test),
        ]
    );
    let sites: Vec<&str> = scan.unannotated.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sites, ["edit"]);
    // The same member outside qa/domains is not a test.
    assert!(scan_file("src/admin/admin.js", text).unannotated.is_empty());
}

/* REQ-044: Trace rules, *.test.ts: a test( call is annotated by a comment
directly before it (the form of qa/plain/wire.test.ts); an id in a string
is a code reference. */
#[test]
fn ts_test_calls_are_tests() {
    let text = "\
describe(\"REQ-047 phone protocol\", () => {
  /* REQ-047: keys and fingerprints. */
  test(\"keys\", () => {
    expect(1).toBe(1);
  });

  test(\"no annotation\", () => {});
  it(\"inside\", () => {
    // REQ-048: inside the call
  });
});
";
    let scan = scan_file("qa/plain/wire.test.ts", text);
    assert_eq!(
        kinds(&scan),
        [
            (1, 47, RefKind::Code),
            (2, 47, RefKind::Test),
            (9, 48, RefKind::Test),
        ]
    );
    let sites: Vec<&str> = scan.unannotated.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(sites, ["no annotation"]);
}

/// A fixture with each gap G-1..G-8 once.
fn gapped() -> Input {
    let test = [Method::Test];
    let requirements = vec![
        req(1, Level::High, Status::Approved, None, &test),
        req(2, Level::Low, Status::Approved, Some(1), &test),
        req(3, Level::Low, Status::Approved, None, &[Method::Review]),
        req(4, Level::High, Status::Deprecated, None, &test),
        req(5, Level::High, Status::Draft, None, &test),
        req(6, Level::High, Status::Approved, None, &[Method::Analysis]),
    ];
    let scan = Scan::merge([
        scan_file("tests/a.rs", "/* REQ-002, REQ-004 */\n#[test]\nfn a() {}\n"),
        scan_file("src/b.rs", "// REQ-099\n#[test]\nfn b() {}\n"),
    ]);
    let issues = vec![
        IssueRef {
            number: 7,
            state: "released".into(),
            requirements: vec!["REQ-001".into(), "REQ-003".into()],
        },
        IssueRef {
            number: 8,
            state: "defined".into(),
            requirements: vec!["REQ-006".into()],
        },
    ];
    Input {
        requirements,
        scan,
        issues: Some(issues),
        register_differs: Some(true),
    }
}

/* REQ-044: AC-14 (pure): each gap G-1..G-8 is found where it is, with the
requirement or the file and line; drafts raise none; review and analysis
are manual and raise none. */
#[test]
fn every_gap_is_found() {
    let trace = build(&gapped(), annotation());
    let found: Vec<(&str, Option<u32>, String)> = trace
        .findings
        .iter()
        .map(|f| (f.gap.code(), f.id.map(|i| i.0), finding_where_of(f)))
        .collect();
    assert_eq!(
        found,
        [
            ("G-1", Some(1), String::new()),
            ("G-2", None, "src/b.rs:3".into()),
            ("G-3", Some(99), "src/b.rs:1".into()),
            ("G-4", Some(4), "tests/a.rs:1".into()),
            ("G-5", Some(3), String::new()),
            ("G-6", Some(2), String::new()),
            ("G-7", Some(1), String::new()),
            ("G-7", Some(3), String::new()),
            ("G-8", None, "docs/requirements.md".into()),
        ]
    );
    assert!(trace.fails());
    let row = |n: u32| trace.rows.iter().find(|r| r.id == ReqId(n)).unwrap();
    assert_eq!(row(1).gaps, [Gap::G1, Gap::G7]);
    assert_eq!(row(2).tests, [("tests/a.rs".to_owned(), 1)]);
    assert_eq!(row(3).issues, [7]);
    assert!(row(5).gaps.is_empty(), "a draft raises no gap");
    assert!(row(6).gaps.is_empty(), "analysis is manual");
}
fn finding_where_of(f: &Finding) -> String {
    match (&f.file, f.line) {
        (Some(file), Some(line)) => format!("{file}:{line}"),
        (Some(file), None) => file.clone(),
        _ => String::new(),
    }
}

/* REQ-044: AC-14, AC-17: without issues (a register in CI) G-6..G-8 are not
raised and the report says issues are not available; a trace without gaps
passes --check. */
#[test]
fn without_issues_and_without_gaps() {
    let mut input = gapped();
    input.issues = None;
    input.register_differs = None;
    let trace = build(&input, annotation());
    assert!(
        !trace
            .findings
            .iter()
            .any(|f| matches!(f.gap, Gap::G6 | Gap::G7 | Gap::G8))
    );
    let text = render(&trace, Format::Text);
    assert!(
        text.starts_with("Trace in annotation mode: wingbox not installed.\nG-6, G-7 and G-8 not checked: issues not available."),
        "{text}"
    );

    let clean = Input {
        requirements: vec![req(1, Level::High, Status::Approved, None, &[Method::Test])],
        scan: scan_file("tests/a.rs", "/* REQ-001 */\n#[test]\nfn a() {}\n"),
        issues: Some(vec![IssueRef {
            number: 1,
            state: "released".into(),
            requirements: vec!["REQ-001".into()],
        }]),
        register_differs: Some(false),
    };
    let trace = build(&clean, Mode::Graph);
    assert!(!trace.fails(), "{:?}", trace.findings);
    assert!(render(&trace, Format::Text).contains("Gaps: none."));
}

/* REQ-044: AC-16: Markdown and CSV hold the same rows, one per gap and one
per requirement. */
#[test]
fn markdown_and_csv_hold_the_same_rows() {
    let trace = build(&gapped(), annotation());
    let md = render(&trace, Format::Markdown);
    let csv = render(&trace, Format::Csv);
    let md_rows: Vec<Vec<String>> = md
        .lines()
        .filter(|l| l.starts_with("| gap |") || l.starts_with("| requirement |"))
        .map(|l| {
            l.strip_prefix("| ")
                .and_then(|l| l.strip_suffix(" |"))
                .unwrap()
                .split(" | ")
                .map(|c| c.trim().to_owned())
                .collect()
        })
        .collect();
    let csv_rows: Vec<Vec<String>> = csv.lines().skip(1).map(csv_fields).collect();
    assert_eq!(md_rows.len(), trace.findings.len() + trace.rows.len());
    assert_eq!(md_rows, csv_rows);
}
/* REQ-044: AC-30: the matrix shows labels in text, md and csv; md and csv
keep the id as a column of its own, the label beside it, for gap rows too. */
#[test]
fn reports_show_labels() {
    let trace = build(&gapped(), annotation());
    let text = render(&trace, Format::Text);
    assert!(
        text.lines()
            .any(|l| l.starts_with("REQ-001 #7 high approved")),
        "{text}"
    );
    assert!(
        text.lines().any(|l| l.starts_with("REQ-002 low approved")),
        "{text}"
    );
    let csv = render(&trace, Format::Csv);
    assert!(csv.starts_with("record,requirement,label,gap,"), "{csv}");
    let rows: Vec<Vec<String>> = csv.lines().skip(1).map(csv_fields).collect();
    let req1 = rows
        .iter()
        .find(|r| r[0] == "requirement" && r[1] == "REQ-001")
        .unwrap();
    assert_eq!(req1[2], "REQ-001 #7");
    let req6 = rows
        .iter()
        .find(|r| r[0] == "requirement" && r[1] == "REQ-006")
        .unwrap();
    assert_eq!(req6[2], "REQ-006 #8");
    for gap in rows.iter().filter(|r| r[0] == "gap" && r[1] == "REQ-003") {
        assert_eq!(gap[2], "REQ-003 #7");
    }
    let md = render(&trace, Format::Markdown);
    assert!(
        md.contains("| requirement | REQ-001 | REQ-001 #7 |"),
        "{md}"
    );
}

/// The fields of one CSV line: quoted fields may hold commas and `""`.
fn csv_fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                fields.last_mut().unwrap().push('"');
            }
            ('"', _) => quoted = !quoted,
            (',', false) => fields.push(String::new()),
            (c, _) => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

proptest! {
    /* REQ-044: AC-16: the same input gives the same bytes, whatever order
    the files were scanned in. */
    #[test]
    fn same_input_same_bytes(order in Just((0..4usize).collect::<Vec<_>>()).prop_shuffle()) {
        let files = [
            ("tests/a.rs", "/* REQ-002, REQ-004 */\n#[test]\nfn a() {}\n"),
            ("src/b.rs", "// REQ-099\n#[test]\nfn b() {}\n"),
            ("src/c.rs", "const A: &str = \"REQ-001\";\n"),
            ("qa/domains/x.ts", "x: async (ctx) => {\n  /* REQ-001 */\n},\n"),
        ];
        let mut input = gapped();
        input.scan = Scan::merge(order.iter().map(|i| scan_file(files[*i].0, files[*i].1)));
        let mut sorted = gapped();
        sorted.scan = Scan::merge(files.iter().map(|(p, t)| scan_file(p, t)));
        for format in [Format::Text, Format::Markdown, Format::Csv] {
            prop_assert_eq!(
                render(&build(&input, annotation()), format),
                render(&build(&sorted, annotation()), format)
            );
        }
    }
}

/* REQ-044: Trace rules and AC-3: a low-level entry without a parent is read
for the trace, which reports it as G-5, while an import still refuses it. */
#[test]
fn the_trace_reads_what_an_import_refuses() {
    let text = "# Requirements\n\n- REQ-001: Orphan\n  level: low\n";
    assert!(crate::requirements::register::import(text).is_err());
    let requirements = crate::requirements::register::read(text).unwrap();
    let trace = build(
        &Input {
            requirements,
            scan: Scan::default(),
            issues: None,
            register_differs: None,
        },
        annotation(),
    );
    assert!(
        trace
            .findings
            .iter()
            .any(|f| f.gap == Gap::G5 && f.id == Some(ReqId(1)))
    );
}

/* REQ-044: AC-15a: the contents of Rust string literals (plain, escaped,
byte, raw with hashes, char literals) are blanked before scanning, line
numbers kept; comments, with their quotes and nesting, stay. */
#[test]
fn rust_string_literals_are_blanked() {
    let id = |n: u32| format!("REQ-{n:03}");
    let text = format!(
        "let a = \"{a}\"; // {b}\nlet r = r#\"x \"{c}\" y\"#;\nlet e = \"\\\"{d}\";\nlet q = '\"'; /* {f} /* nested */ \"{g}\" */\nfn l<'a>(x: &'a str) {{}} // {h}\nlet m = b\"{i}\\\n{j}\";\n",
        a = id(1),
        b = id(2),
        c = id(3),
        d = id(4),
        f = id(6),
        g = id(7),
        h = id(8),
        i = id(9),
        j = id(10)
    );
    let out = scan::blank_rust_strings(&text);
    assert_eq!(out.lines().count(), text.lines().count());
    let found: Vec<u32> = scan_file("src/x.rs", &text)
        .refs
        .iter()
        .map(|r| r.id.0)
        .collect();
    assert_eq!(found, [2, 6, 7, 8], "{out}");
}

/* REQ-044: AC-15a: this repository's own trace tests trace clean: the ids in
their fixtures (inside string literals) are not references, and a test
written inside a fixture string is not a test site (G-2). */
#[test]
fn the_trace_tests_trace_clean() {
    let fixtures = [1234, 10, 11, 12, 13, 99];
    for (path, text) in [
        ("src/trace_tests.rs", include_str!("trace_tests.rs")),
        ("tests/trace.rs", include_str!("../tests/trace.rs")),
    ] {
        let scan = scan_file(path, text);
        let leaked: Vec<String> = scan
            .refs
            .iter()
            .filter(|r| fixtures.contains(&r.id.0))
            .map(|r| format!("{} at {}:{}", r.id, r.file, r.line))
            .collect();
        assert!(leaked.is_empty(), "{leaked:?}");
        // Test detection runs on the blanked text too: `#[test] fn bare()`
        // inside a fixture string is no test site. Every real test in these
        // files is annotated, so none is left unannotated.
        let sites: Vec<String> = scan
            .unannotated
            .iter()
            .map(|t| format!("{} at {}:{}", t.name, t.file, t.line))
            .collect();
        assert!(sites.is_empty(), "{sites:?}");
    }
}
