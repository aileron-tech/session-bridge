use super::register::{self, Imported};
use super::*;
use proptest::prelude::*;

fn id(n: u32) -> ReqId {
    ReqId(n)
}
fn high(n: u32, text: &str) -> Requirement {
    Requirement {
        id: id(n),
        text: text.into(),
        level: Level::High,
        parent: None,
        derived: false,
        status: Status::Approved,
        methods: Methods::test(),
        history: vec![],
    }
}
fn low(n: u32, parent: u32, text: &str) -> Requirement {
    Requirement {
        level: Level::Low,
        parent: Some(id(parent)),
        ..high(n, text)
    }
}
fn draft(text: &str) -> Draft {
    Draft {
        text: text.into(),
        level: Level::High,
        parent: None,
        derived: false,
        status: None,
        methods: Methods::test(),
        note: String::new(),
    }
}
/// The field a refusal names: its message up to the first ':'.
fn field_of(error: ReqError) -> String {
    error
        .to_string()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_owned()
}

/* REQ-044: AC-2: ids are REQ- and at least 3 digits in one canonical form, so parse and display round-trip; the next id is the highest plus one, deprecated included. */
#[test]
fn ids_are_canonical_and_never_reused() {
    for (text, n) in [
        ("REQ-001", 1),
        ("REQ-044", 44),
        ("REQ-999", 999),
        ("REQ-1000", 1000),
        ("REQ-12345", 12345),
    ] {
        assert_eq!(ReqId::parse(text), Ok(id(n)));
        assert_eq!(id(n).to_string(), text);
    }
    for bad in [
        "REQ-01",
        "REQ-0001",
        "REQ-0123",
        "req-001",
        "REQ-00a",
        "REQ-",
        "REQ-001 ",
        "REQ-99999999999",
    ] {
        assert_eq!(ReqId::parse(bad), Err(ReqError::Id(bad.into())), "{bad}");
    }
    let mut deprecated = high(7, "Old");
    deprecated.status = Status::Deprecated;
    let existing = vec![high(1, "One"), deprecated];
    assert_eq!(next_id(&existing), id(8));
    assert_eq!(next_id(&[]), id(1));
    let made = create(&existing, draft("New"), Who::User, 5).unwrap();
    assert_eq!(made.id, id(8));
    assert_eq!(
        made.status,
        Status::Draft,
        "a new requirement is a draft unless given"
    );
}

/* REQ-044: AC-3: each rule refuses with a message that starts with the field it is about. */
#[test]
fn refusals_name_the_field() {
    let existing = vec![high(1, "Parent"), low(2, 1, "Child")];
    let cases: Vec<(&str, Requirement)> = vec![
        ("text", high(9, "")),
        ("text", high(9, &"x".repeat(TEXT_MAX + 1))),
        ("text", high(9, "tab\there")),
        ("text", high(9, "carriage\rreturn")),
        ("text", high(9, "zero\u{200B}width")),
        (
            "parent",
            Requirement {
                parent: Some(id(1)),
                ..high(9, "High with a parent")
            },
        ),
        (
            "derived",
            Requirement {
                derived: true,
                ..high(9, "High and derived")
            },
        ),
        (
            "parent",
            Requirement {
                parent: None,
                ..low(9, 1, "Low without parent")
            },
        ),
        (
            "parent",
            Requirement {
                derived: true,
                ..low(9, 1, "Low with both")
            },
        ),
        ("parent", low(9, 5, "Unknown parent")),
        ("parent", low(9, 2, "Low-level parent")),
        (
            "level",
            Requirement {
                level: Level::Low,
                derived: true,
                ..high(1, "Has children")
            },
        ),
    ];
    for (want, req) in cases {
        let error = check(&req, &existing).expect_err(&req.text);
        assert_eq!(field_of(error.clone()), want, "{error}");
    }
    assert_eq!(
        check(&low(9, 5, "x"), &existing).unwrap_err().to_string(),
        "parent: REQ-005 does not exist"
    );
    assert_eq!(
        check(&low(9, 2, "x"), &existing).unwrap_err().to_string(),
        "parent: REQ-002 is not high level"
    );
    assert_eq!(field_of(Level::parse("medium").unwrap_err()), "level");
    assert_eq!(field_of(Status::parse("done").unwrap_err()), "status");
    assert_eq!(
        field_of(Methods::parse("test, proof").unwrap_err()),
        "verification"
    );
    assert_eq!(field_of(Methods::new([]).unwrap_err()), "verification");
    assert_eq!(
        field_of(check_note(&"n".repeat(TEXT_MAX + 1)).unwrap_err()),
        "note"
    );
    assert!(
        check(&high(9, "Line one\nline two"), &existing).is_ok(),
        "line breaks are allowed"
    );
    assert!(check(&low(9, 1, "Fine"), &existing).is_ok());
    assert!(
        check(
            &Requirement {
                parent: None,
                derived: true,
                ..low(9, 1, "Derived")
            },
            &existing
        )
        .is_ok()
    );
}

/* REQ-044: AC-4: a create records every field it sets; an update appends one entry naming only the changed fields; a refusal or an empty change appends nothing and leaves the input as it was. */
#[test]
fn history_records_exactly_the_change() {
    let existing = vec![high(1, "Parent")];
    let made = create(
        &existing,
        Draft {
            level: Level::Low,
            parent: Some(id(1)),
            note: "first".into(),
            ..draft("  Child  ")
        },
        Who::Session("mono-req-1".into()),
        10,
    )
    .unwrap();
    assert_eq!(made.text, "Child", "stored trimmed");
    assert_eq!(made.version(), 1);
    let first = &made.history[0];
    assert_eq!(
        (first.who.clone(), first.at, first.note.as_str()),
        (Who::Session("mono-req-1".into()), 10, "first")
    );
    assert_eq!(
        first.fields.iter().map(|f| f.field).collect::<Vec<_>>(),
        [
            Field::Text,
            Field::Level,
            Field::Parent,
            Field::Derived,
            Field::Status,
            Field::Verification
        ]
    );
    assert!(first.fields.iter().all(|f| f.old.is_none()));

    let all = vec![existing[0].clone(), made.clone()];
    let patch = Patch {
        status: Some(Status::Approved),
        methods: Some(Methods::parse("review, test").unwrap()),
        note: "reviewed".into(),
        ..Patch::default()
    };
    let next = update(&made, patch, Who::User, 20, &all).unwrap();
    assert_eq!(next.version(), 2);
    let entry = next.history.last().unwrap();
    assert_eq!(entry.who, Who::User);
    assert_eq!(
        entry.fields,
        vec![
            FieldChange {
                field: Field::Status,
                old: Some("draft".into()),
                new: Some("approved".into())
            },
            FieldChange {
                field: Field::Verification,
                old: Some("test".into()),
                new: Some("test, review".into())
            },
        ]
    );

    let before = next.clone();
    let refused = update(
        &next,
        Patch {
            parent: Some(id(9)),
            ..Patch::default()
        },
        Who::User,
        30,
        &all,
    );
    assert_eq!(field_of(refused.unwrap_err()), "parent");
    assert_eq!(next, before, "a refusal changes nothing");
    assert_eq!(
        update(
            &next,
            Patch {
                status: Some(Status::Approved),
                ..Patch::default()
            },
            Who::User,
            30,
            &all
        ),
        Err(ReqError::NothingToChange)
    );
    // Low to derived: the parent goes, and the entry says so.
    let derived = update(
        &next,
        Patch {
            clear_parent: true,
            derived: Some(true),
            ..Patch::default()
        },
        Who::User,
        40,
        &all,
    )
    .unwrap();
    assert_eq!(
        derived.history.last().unwrap().fields,
        vec![
            FieldChange {
                field: Field::Parent,
                old: Some("REQ-001".into()),
                new: None
            },
            FieldChange {
                field: Field::Derived,
                old: Some("no".into()),
                new: Some("yes".into())
            },
        ]
    );
}

/* REQ-044: A requirement keeps its id as text (REQ-NNN) when serialized, and reads back the same. */
#[test]
fn requirements_serialize_with_text_ids() {
    let req = create(
        &[],
        draft("Serializes"),
        Who::Import("docs/requirements.md".into()),
        1,
    )
    .unwrap();
    let json = serde_json::to_value(&req).unwrap();
    assert_eq!(json["id"], "REQ-001");
    assert_eq!(json["methods"], serde_json::json!(["test"]));
    assert_eq!(
        json["history"][0]["who"],
        serde_json::json!({"kind": "import", "name": "docs/requirements.md"})
    );
    assert_eq!(serde_json::from_value::<Requirement>(json).unwrap(), req);
    assert!(serde_json::from_value::<ReqId>(serde_json::json!("REQ-0001")).is_err());
}

fn fixture() -> Vec<Requirement> {
    let mut child = low(
        44,
        43,
        "The tab lists requirements\n\n  indented line\nlevel: looks like an attribute line",
    );
    child.status = Status::Draft;
    child.methods = Methods::parse("test, review").unwrap();
    let mut derived = Requirement {
        parent: None,
        derived: true,
        ..low(45, 43, "Logs rotate")
    };
    derived.methods = Methods::parse("analysis").unwrap();
    vec![
        child,
        high(43, "Issues along the SDLC"),
        high(46, "Two lines\nstatus: approved"),
        derived,
        high(1, "Discover sessions"),
    ]
}

/* REQ-044: AC-6: export writes the register format in id order, attributes only where they differ from the defaults, and the same requirements always give the same bytes. */
#[test]
fn export_writes_the_register_format() {
    let text = register::export(&fixture());
    assert_eq!(
        text,
        "# Requirements\n\n\
         - REQ-001: Discover sessions\n\n\
         - REQ-043: Issues along the SDLC\n\n\
         - REQ-044: The tab lists requirements\n  \n    indented line\n  level: looks like an attribute line\n  level: low; parent: REQ-043; status: draft; verification: test, review\n\n\
         - REQ-045: Logs rotate\n  level: low; derived: yes; verification: analysis\n\n\
         - REQ-046: Two lines\n  status: approved\n  status: approved\n"
    );
    let mut shuffled = fixture();
    shuffled.reverse();
    assert_eq!(
        register::export(&shuffled),
        text,
        "same requirements, same bytes"
    );
    assert_eq!(register::export(&[]), "# Requirements\n");
}

/* REQ-044: AC-27, AC-28: the export writes `issues: #6, #12` last on a linked requirement's attribute line and nothing for an unlinked one; importing it gives the same requirements and no links; two exports are identical; a register exported before a link differs from the export after it (G-8). */
#[test]
fn export_lists_the_issues() {
    use super::label::Links;
    let named = [
        (12, vec!["REQ-001".to_string()]),
        (6, vec!["REQ-001".to_string(), "REQ-045".to_string()]),
    ];
    let links = Links::from_issues(named.iter().map(|(n, ids)| (*n, ids.as_slice())));
    let text = register::export_with(&fixture(), &links);
    assert!(
        text.contains("- REQ-001: Discover sessions\n  issues: #6, #12\n"),
        "{text}"
    );
    assert!(
        text.contains("  level: low; derived: yes; verification: analysis; issues: #6\n"),
        "{text}"
    );
    assert!(
        text.contains("- REQ-043: Issues along the SDLC\n\n"),
        "unlinked: no attribute line\n{text}"
    );
    assert_eq!(register::import(&text).unwrap(), as_imported(&fixture()));
    let mut shuffled = fixture();
    shuffled.reverse();
    assert_eq!(
        register::export_with(&shuffled, &links),
        text,
        "same store, same bytes"
    );
    assert_ne!(
        register::export(&fixture()),
        text,
        "exported before the link: G-8"
    );
    // A text whose last line looks like the new key stays text.
    let tricky = vec![high(9, "Shows links\nissues: #1")];
    let exported = register::export_with(&tricky, &Links::default());
    assert_eq!(register::import(&exported).unwrap(), as_imported(&tricky));
}

fn as_imported(reqs: &[Requirement]) -> Vec<Imported> {
    let mut out: Vec<Imported> = reqs.iter().map(Imported::from).collect();
    out.sort_by_key(|r| r.id);
    out
}

/* REQ-044: AC-7: importing an export gives the same requirements, history aside (the fixture's tricky texts included). */
#[test]
fn the_fixture_round_trips() {
    let reqs = fixture();
    assert_eq!(
        register::import(&register::export(&reqs)).unwrap(),
        as_imported(&reqs)
    );
}

/* REQ-044: AC-8: this repository's hand-written register imports: every "- REQ-" line is one high-level, approved, test-verified requirement with its text, and nothing else becomes one. */
#[test]
fn the_repository_register_imports() {
    let file = include_str!("../docs/requirements.md");
    let lines: Vec<&str> = file.lines().filter(|l| l.starts_with("- REQ-")).collect();
    let imported = register::import(file).unwrap();
    assert_eq!(imported.len(), lines.len());
    assert!(imported.len() >= 42);
    for (req, line) in imported.iter().zip(&lines) {
        assert_eq!(
            (req.level, req.status, &req.methods, req.parent, req.derived),
            (Level::High, Status::Approved, &Methods::test(), None, false),
            "{}",
            req.id
        );
        assert_eq!(format!("- {}: {}", req.id, req.text), line.trim_end());
    }
}

/* REQ-044: AC-9's import rules: a duplicate id, a bad attribute value, an unknown parent and a malformed id line are each refused for the whole register; prose and headings are ignored. */
#[test]
fn import_refuses_bad_registers() {
    let refused = |text: &str| register::import(text).unwrap_err().to_string();
    assert_eq!(
        refused("- REQ-001: One\n- REQ-001: Again\n"),
        "id: REQ-001 appears twice"
    );
    assert_eq!(
        refused("- REQ-001: One\n  level: medium\n"),
        "level: one of high, low (in REQ-001)"
    );
    assert_eq!(
        refused("- REQ-001: One\n- REQ-002: Two\n  level: low; parent: REQ-009\n"),
        "parent: REQ-009 does not exist (in REQ-002)"
    );
    assert_eq!(
        refused("- REQ-01: Short id\n"),
        "id: REQ-01 is not a requirement id"
    );
    assert_eq!(
        refused("- REQ-001:\n"),
        "text: 1 to 4000 characters (in REQ-001)"
    );
    let ok = register::import("Intro prose.\n\n## Heading\n- REQ-002: Two\n\n  not part of REQ-002 after a blank line\n- not a requirement\n").unwrap();
    assert_eq!(ok.len(), 1);
    assert_eq!(ok[0].text, "Two");
    assert_eq!(
        register::import("- REQ-003: Windows\r\n  line two\r\n").unwrap()[0].text,
        "Windows\nline two"
    );
}

/// A text line for the round trip: words, spaces, unicode, sometimes the
/// shape of an attribute line or of an entry line.
fn text_line() -> impl Strategy<Value = String> {
    prop_oneof![
        "[a-zA-Z0-9 .,:;!?()-]{0,30}",
        "\\PC{0,12}",
        Just(String::new()),
        Just("  leading spaces".to_owned()),
        Just("status: approved".to_owned()),
        Just("level: low; parent: REQ-001".to_owned()),
        Just("level: nonsense".to_owned()),
        Just("- REQ-777: looks like an entry".to_owned()),
    ]
}
fn text() -> impl Strategy<Value = String> {
    prop::collection::vec(text_line(), 1..5)
        .prop_map(|lines| lines.join("\n"))
        .prop_filter_map("a valid text", |t| check_text(&t).ok())
}
/// A valid set: high-level requirements, then low-level ones under them or
/// derived, with random statuses and methods.
fn register_set() -> impl Strategy<Value = Vec<Requirement>> {
    let status = prop_oneof![
        Just(Status::Draft),
        Just(Status::Approved),
        Just(Status::Deprecated)
    ];
    let methods = prop::collection::vec(
        prop_oneof![
            Just(Method::Test),
            Just(Method::Review),
            Just(Method::Analysis)
        ],
        1..3,
    )
    .prop_map(|m| Methods::new(m).unwrap());
    let high_part = prop::collection::vec((text(), status.clone(), methods.clone()), 1..4);
    let low_part = prop::collection::vec(
        (
            text(),
            status,
            methods,
            any::<prop::sample::Index>(),
            any::<bool>(),
        ),
        0..4,
    );
    (high_part, low_part).prop_map(|(highs, lows)| {
        let mut out = Vec::new();
        for (i, (text, status, methods)) in highs.iter().enumerate() {
            out.push(Requirement {
                status: *status,
                methods: methods.clone(),
                ..high(i as u32 * 3 + 1, text)
            });
        }
        let parents: Vec<ReqId> = out.iter().map(|r| r.id).collect();
        for (i, (text, status, methods, pick, derived)) in lows.into_iter().enumerate() {
            let parent = (!derived).then(|| parents[pick.index(parents.len())]);
            out.push(Requirement {
                id: id(100 + i as u32),
                level: Level::Low,
                parent,
                derived,
                status,
                methods,
                ..high(0, &text)
            });
        }
        out
    })
}

/* REQ-044: AC-25: a label is the id, then the numbers of the issues naming it, ascending; the bare id with none. */
#[test]
fn labels() {
    use super::label::{Links, label};
    let issues = [
        (12, vec!["REQ-051".to_string()]),
        (6, vec!["REQ-051".to_string(), "REQ-007".to_string()]),
        (9, vec!["not an id".to_string()]),
    ];
    let links = Links::from_issues(issues.iter().map(|(n, ids)| (*n, ids.as_slice())));
    assert_eq!(label(id(51), links.of(id(51))), "REQ-051 #6 #12");
    assert_eq!(label(id(7), links.of(id(7))), "REQ-007 #6");
    assert_eq!(label(id(2), links.of(id(2))), "REQ-002");
}

/* REQ-044: AC-26: a label given as an id is refused, naming the id to give. */
#[test]
fn a_label_is_no_id() {
    assert_eq!(
        ReqId::parse("REQ-051 #6 #12"),
        Err(ReqError::Label {
            label: "REQ-051 #6 #12".into(),
            id: id(51)
        })
    );
    assert_eq!(
        ReqId::parse("REQ-051 #6").unwrap_err().to_string(),
        "id: give the id alone (REQ-051), not its label \"REQ-051 #6\""
    );
    for bad in ["REQ-051 #", "REQ-051 #6x", "REQ-51 #6", "REQ-051 # 6"] {
        assert_eq!(ReqId::parse(bad), Err(ReqError::Id(bad.into())), "{bad}");
    }
    // Through serde too (the tools' and the store's way in).
    let parsed: Result<ReqId, _> = serde_json::from_str("\"REQ-051 #6\"");
    assert!(parsed.unwrap_err().to_string().contains("not its label"));
}

proptest! {
    /* REQ-044: AC-25: for random link sets, a label's numbers are exactly the issues naming the id, ascending. */
    #[test]
    fn label_numbers_are_the_naming_issues(
        named in proptest::collection::btree_map(1u32..500, proptest::collection::btree_set(1u32..6, 0..4), 0..30),
        asked in 1u32..6,
    ) {
        use super::label::{Links, label};
        let issues: Vec<(u32, Vec<String>)> = named
            .iter()
            .map(|(n, ids)| (*n, ids.iter().map(|i| id(*i).to_string()).collect()))
            .collect();
        let links = Links::from_issues(issues.iter().map(|(n, ids)| (*n, ids.as_slice())));
        let text = label(id(asked), links.of(id(asked)));
        let want: Vec<u32> = named.iter().filter(|(_, ids)| ids.contains(&asked)).map(|(n, _)| *n).collect();
        let got: Vec<u32> = text.split(" #").skip(1).map(|n| n.parse().unwrap()).collect();
        prop_assert_eq!(text.split(" #").next().unwrap(), id(asked).to_string());
        prop_assert_eq!(got, want);
    }

    /* REQ-044: AC-7: for any valid set of requirements (multi-line texts, empty lines, leading spaces, unicode, lines shaped like attributes or entries), importing the export gives the same requirements. */
    #[test]
    fn export_then_import_is_identity(set in register_set()) {
        let exported = register::export(&set);
        prop_assert_eq!(register::import(&exported).unwrap(), as_imported(&set));
        prop_assert_eq!(register::export(&set), exported);
    }
}
