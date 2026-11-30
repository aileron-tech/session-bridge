use super::board::{self, Filter};
use super::fields::{self, Context, Edit, NewIssue};
use super::*;
use crate::workflow::{Workflow, default_workflow, states::*};
use proptest::prelude::*;

// REQ-048 refactor: the default workflow in place of the fixed State enum.
fn wf() -> Workflow {
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
    }
    workflow
}
fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn all_states() -> Vec<StateId> {
    wf().states.into_iter().map(|s| s.id).collect()
}
fn by(who: Who) -> Mover {
    Mover::new(who, Vec::new())
}

const LIVE: [&str; 3] = ["mono-developer-1", "mono-reviewer-1", "mono-qa-1"];
fn context() -> Context<'static> {
    Context {
        exists: &|n| n <= 9,
        live: &|name| LIVE.contains(&name),
    }
}
fn dev() -> Who {
    Who::Session("mono-developer-1".into())
}
fn reviewer() -> Who {
    Who::Session("mono-reviewer-1".into())
}
fn new_issue(title: &str) -> NewIssue {
    NewIssue {
        title: title.into(),
        criteria: vec!["The board lists it".into()],
        assigned: Some("mono-developer-1".into()),
        ..NewIssue::default()
    }
}
fn issue_in(state: StateId) -> Issue {
    let mut issue = fields::create(
        1,
        new_issue("Fix login"),
        &st(DEFINED),
        dev(),
        10,
        &context(),
    )
    .unwrap();
    issue.state = state;
    issue.record_assignment(
        &Roster::new([("mono-developer-1".into(), Some("developer".into()))]),
        dev(),
        10,
    );
    issue
}
fn go(to: StateId, result: Option<Verdict>, evidence: &str, commit: &str) -> Move {
    Move {
        to,
        note: "done".into(),
        result,
        evidence: evidence.into(),
        commit: commit.into(),
    }
}
/// A move that meets every check its target can have.
fn complete(to: StateId, from: StateId) -> Move {
    let result = match (from.as_str(), to.as_str()) {
        (_, FIX) => Some(Verdict::NotPass),
        (REVIEW, QA) | (QA, RELEASED) => Some(Verdict::Pass),
        _ => None,
    };
    go(to, result, "42 passed", "abc123")
}

/* REQ-060: AC-2: each allowed move succeeds when its check is met, and
every other (from, to) pair is refused naming the move with the issue
unchanged. */
#[test]
fn allows_only_the_moves_in_the_table() {
    let allowed = [
        (st(DEFINED), st(IN_PROGRESS)),
        (st(IN_PROGRESS), st(REVIEW)),
        (st(REVIEW), st(QA)),
        (st(REVIEW), st(FIX)),
        (st(FIX), st(REVIEW)),
        (st(QA), st(RELEASED)),
        (st(QA), st(FIX)),
        (st(RELEASED), st(FIX)),
    ];
    for from in all_states() {
        for to in all_states() {
            let issue = issue_in(from.clone());
            let ok = allowed.contains(&(from.clone(), to.clone()))
                || (from != st(CLOSED) && to == st(CLOSED));
            let got = apply_move(
                &wf(),
                &issue,
                &Mover::User,
                complete(to.clone(), from.clone()),
                20,
            );
            if ok {
                let moved = got.unwrap_or_else(|e| panic!("{from} -> {to}: {e}"));
                assert_eq!(moved.state, to);
            } else {
                assert_eq!(
                    got.unwrap_err().to_string(),
                    format!("Move {from} -> {to} is not allowed")
                );
            }
        }
    }
    assert!(wf().targets(&st(CLOSED)).is_empty());
}

/* REQ-060: AC-3: an unmet exit check refuses the move naming the missing
item. */
#[test]
fn names_the_missing_item_of_each_exit_check() {
    let refused = |issue: &Issue, who: Who, change: Move| {
        apply_move(&wf(), issue, &by(who), change, 20)
            .unwrap_err()
            .to_string()
    };
    let mut bare = issue_in(st(DEFINED));
    bare.criteria.clear();
    assert!(
        refused(&bare, dev(), go(st(IN_PROGRESS), None, "", ""))
            .ends_with("needs acceptance criteria")
    );
    let mut ownerless = issue_in(st(DEFINED));
    ownerless.assigned = None;
    assert!(
        refused(&ownerless, dev(), go(st(IN_PROGRESS), None, "", "")).ends_with("needs assigned")
    );
    let mut review = issue_in(st(REVIEW));
    review.record_author("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", None);
    assert!(refused(&review, reviewer(), go(st(QA), None, "x", "")).ends_with("needs result PASS"));
    assert!(
        refused(
            &review,
            reviewer(),
            go(st(QA), Some(Verdict::NotPass), "x", "")
        )
        .ends_with("needs result PASS")
    );
    assert!(
        refused(
            &review,
            reviewer(),
            go(st(QA), Some(Verdict::Pass), " ", "")
        )
        .ends_with("needs evidence")
    );
    assert!(
        refused(
            &review,
            Who::Session("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()),
            go(st(QA), Some(Verdict::Pass), "x", "")
        )
        .ends_with("reviewer must not be the owner")
    );
    // The user is never the owner.
    assert!(
        apply_move(
            &wf(),
            &review,
            &by(Who::User),
            go(st(QA), Some(Verdict::Pass), "x", ""),
            20
        )
        .is_ok()
    );
    assert!(
        refused(
            &review,
            reviewer(),
            go(st(FIX), Some(Verdict::Pass), "", "")
        )
        .ends_with("needs result NOT PASS")
    );
    let qa = issue_in(st(QA));
    assert!(
        refused(
            &qa,
            reviewer(),
            go(st(RELEASED), Some(Verdict::Pass), "", "abc")
        )
        .ends_with("needs evidence")
    );
    assert!(
        refused(
            &qa,
            reviewer(),
            go(st(RELEASED), Some(Verdict::Pass), "ok", "")
        )
        .ends_with("needs commit")
    );
    let mut silent = go(st(CLOSED), None, "", "");
    silent.note = "  ".into();
    assert!(refused(&qa, reviewer(), silent.clone()).ends_with("needs reason"));
    silent.to = st(FIX);
    silent.result = Some(Verdict::NotPass);
    assert!(refused(&qa, reviewer(), silent).ends_with("needs note"));
}

/* REQ-060: AC-4: a successful create, edit and move each append exactly
one history entry with who, when, from, to, result, note, evidence and
commit; a refused one appends none. */
#[test]
fn appends_one_history_entry_per_change() {
    let created =
        fields::create(3, new_issue("Search"), &st(DEFINED), dev(), 10, &context()).unwrap();
    assert_eq!(created.history.len(), 1);
    assert_eq!(created.history[0].kind, ChangeKind::Create);
    assert_eq!(
        (created.number, created.priority, created.state.clone()),
        (3, 3, st(DEFINED))
    );
    let edited = fields::edit(
        &created,
        Edit {
            next_step: Some("write the query".into()),
            note: "plan".into(),
            ..Edit::default()
        },
        reviewer(),
        11,
        &context(),
    )
    .unwrap();
    assert_eq!(edited.history.len(), 2);
    assert_eq!(edited.history[1].who, reviewer());
    assert_eq!(
        (edited.history[1].kind, edited.history[1].at),
        (ChangeKind::Edit, 11)
    );
    let moved = apply_move(
        &wf(),
        &edited,
        &by(dev()),
        go(st(IN_PROGRESS), None, "", ""),
        12,
    )
    .unwrap();
    let entry = moved.history.last().unwrap();
    assert_eq!(moved.history.len(), 3);
    assert_eq!(
        (
            entry.kind,
            entry.from.clone(),
            entry.to.clone(),
            entry.at,
            entry.note.as_str()
        ),
        (
            ChangeKind::Move,
            Some(st(DEFINED)),
            Some(st(IN_PROGRESS)),
            12,
            "done"
        )
    );
    assert_eq!(moved.version(), 3);
    assert!(apply_move(&wf(), &moved, &by(dev()), go(st(QA), None, "", ""), 13).is_err());
    assert!(fields::edit(&moved, Edit::default(), dev(), 13, &context()).is_err());
}

/* REQ-060: AC-5: each field limit refuses the first value outside it and
names the field; text with control or format characters is refused, not
cleaned. */
#[test]
fn refuses_the_first_value_outside_each_limit() {
    let ctx = context();
    let field_of = |new: NewIssue| match fields::create(1, new, &st(DEFINED), dev(), 1, &ctx) {
        Err(IssueError::Field { field, .. }) => field,
        other => panic!("{other:?}"),
    };
    let ok = |new: NewIssue| fields::create(1, new, &st(DEFINED), dev(), 1, &ctx).is_ok();
    let with = |f: &dyn Fn(&mut NewIssue)| {
        let mut new = new_issue("t");
        f(&mut new);
        new
    };
    assert!(ok(with(&|n| n.title = "x".repeat(200))));
    assert_eq!(field_of(with(&|n| n.title = "x".repeat(201))), "title");
    assert_eq!(field_of(with(&|n| n.title = "   ".into())), "title");
    assert_eq!(field_of(with(&|n| n.title = "a\nb".into())), "title");
    assert_eq!(field_of(with(&|n| n.title = "a\u{202e}b".into())), "title");
    assert!(ok(with(&|n| n.criteria = vec!["x".repeat(500); 20])));
    assert_eq!(
        field_of(with(&|n| n.criteria = vec!["x".into(); 21])),
        "acceptance criteria"
    );
    assert_eq!(
        field_of(with(&|n| n.criteria = vec!["x".repeat(501)])),
        "acceptance criteria"
    );
    assert_eq!(
        field_of(with(&|n| n.criteria = vec![" ".into()])),
        "acceptance criteria"
    );
    assert!(ok(with(&|n| n.criteria = vec!["line\n\tbreak".into()])));
    assert!(ok(with(&|n| n.next_step = "x".repeat(500))));
    assert_eq!(
        field_of(with(&|n| n.next_step = "x".repeat(501))),
        "next step"
    );
    assert_eq!(field_of(with(&|n| n.blocker = "x".repeat(501))), "blocker");
    assert!(ok(with(&|n| n.note = "x\n".repeat(2000))));
    assert_eq!(field_of(with(&|n| n.note = "x".repeat(4001))), "note");
    assert_eq!(field_of(with(&|n| n.note = "bell\u{7}".into())), "note");
    assert!(ok(with(
        &|n| n.requirements = (100..120).map(|i| format!("REQ-{i}")).collect()
    )));
    assert_eq!(
        field_of(with(
            &|n| n.requirements = (100..121).map(|i| format!("REQ-{i}")).collect()
        )),
        "requirements"
    );
    for bad in ["REQ-12", "req-123", "REQ-12a", "REQ-"] {
        assert_eq!(
            field_of(with(&|n| n.requirements = vec![bad.into()])),
            "requirements",
            "{bad}"
        );
    }
    assert_eq!(
        field_of(with(
            &|n| n.requirements = vec!["REQ-043".into(), "REQ-043".into()]
        )),
        "requirements"
    );
    assert_eq!(
        field_of(with(&|n| n.assigned = Some("not-live".into()))),
        "assigned"
    );
    assert_eq!(
        field_of(with(&|n| n.assigned = Some(String::new()))),
        "assigned"
    );
    let mut issue = issue_in(st(REVIEW));
    assert_eq!(
        apply_move(
            &wf(),
            &issue,
            &by(reviewer()),
            go(st(QA), Some(Verdict::Pass), &"e".repeat(4001), ""),
            2
        )
        .unwrap_err(),
        IssueError::Field {
            field: "evidence",
            limit: "at most 4000 characters".into()
        }
    );
    issue.state = st(QA);
    assert!(matches!(
        apply_move(
            &wf(),
            &issue,
            &by(reviewer()),
            go(st(RELEASED), Some(Verdict::Pass), "e", &"c".repeat(201)),
            2
        ),
        Err(IssueError::Field {
            field: "commit",
            ..
        })
    ));
}

/* REQ-060: AC-6 and AC-13: waits_for naming a missing issue or the issue
itself is refused; the blocker mark is on while the waited-for issue is
open and off after; an owner must be live when set and is kept by name
after. */
#[test]
fn marks_blockers_and_checks_waits_for_and_owners() {
    let ctx = context();
    let one = fields::create(1, new_issue("First"), &st(DEFINED), dev(), 1, &ctx).unwrap();
    let waits = |n| {
        fields::edit(
            &one,
            Edit {
                waits_for: Some(Some(n)),
                ..Edit::default()
            },
            dev(),
            2,
            &ctx,
        )
    };
    assert_eq!(waits(1).unwrap_err(), IssueError::WaitsForItself(1));
    assert_eq!(waits(10).unwrap_err(), IssueError::NotFound(10));
    let mut first = waits(2).unwrap();
    let mut second = fields::create(2, new_issue("Second"), &st(DEFINED), dev(), 1, &ctx).unwrap();
    for (state, blocked) in [(st(QA), true), (st(RELEASED), false), (st(CLOSED), false)] {
        second.state = state.clone();
        let issues = [first.clone(), second.clone()];
        let state_of = |n: u32| board::state_of(&issues, n);
        assert_eq!(
            board::is_blocked(&wf(), &first, &state_of),
            blocked,
            "{state}"
        );
    }
    first.blocker = "waits for the user".into();
    assert!(board::is_blocked(&wf(), &first, &|_| None));
    let cleared = fields::edit(
        &first,
        Edit {
            assigned: Some(None),
            ..Edit::default()
        },
        dev(),
        3,
        &ctx,
    )
    .unwrap();
    assert_eq!(cleared.assigned, None);
    // Kept by name after that session ends: no check on a stored owner.
    let ended = Context {
        exists: &|_| true,
        live: &|_| false,
    };
    let renamed = fields::edit(
        &first,
        Edit {
            title: Some("Renamed".into()),
            ..Edit::default()
        },
        dev(),
        3,
        &ended,
    )
    .unwrap();
    assert_eq!(renamed.assigned.as_deref(), Some("mono-developer-1"));
}

/* REQ-060: AC-14: the default list is open issues in priority, then number
order; state, owner and blocked narrow it; include_closed adds released and
closed; the table escapes | and line breaks. */
#[test]
fn lists_open_issues_in_board_order_with_a_table() {
    let ctx = context();
    let mut issues: Vec<Issue> = (1..=5)
        .map(|n| {
            fields::create(
                n,
                new_issue(&format!("Issue {n}")),
                &st(DEFINED),
                dev(),
                1,
                &ctx,
            )
            .unwrap()
        })
        .collect();
    issues[0].priority = 9;
    issues[1].state = st(RELEASED);
    issues[2].state = st(CLOSED);
    issues[3].assigned = Some("mono-qa-1".into());
    issues[4].blocker = "a | b\nc".into();
    let numbers = |filter: Filter| -> Vec<u32> {
        board::list(&wf(), &issues, &filter)
            .iter()
            .map(|(i, _)| i.number)
            .collect()
    };
    assert_eq!(numbers(Filter::default()), [4, 5, 1]);
    assert_eq!(
        numbers(Filter {
            include_closed: true,
            ..Filter::default()
        }),
        [2, 3, 4, 5, 1]
    );
    assert_eq!(
        numbers(Filter {
            assigned: Some("mono-qa-1".into()),
            ..Filter::default()
        }),
        [4]
    );
    assert_eq!(
        numbers(Filter {
            blocked: Some(true),
            ..Filter::default()
        }),
        [5]
    );
    assert_eq!(
        numbers(Filter {
            state: Some(st(RELEASED)),
            ..Filter::default()
        }),
        Vec::<u32>::new()
    );
    assert_eq!(
        numbers(Filter {
            state: Some(st(RELEASED)),
            include_closed: true,
            ..Filter::default()
        }),
        [2]
    );
    let rows: Vec<_> = board::list(&wf(), &issues, &Filter::default())
        .into_iter()
        .map(|(i, blocked)| super::view::IssueRow::new(i, blocked, None))
        .collect();
    let table = board::table(&rows);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(
        lines[0],
        "| issue | state | assigned | next step | blocker |"
    );
    assert_eq!(lines.len(), 5, "{table}");
    assert_eq!(
        lines[3],
        "| #5 Issue 5 | defined | mono-developer-1 |  | a \\| b\\nc |"
    );
}

/* REQ-060: cards expose one current assigned identity and hide historical slots. */
#[test]
fn a_card_names_only_the_current_assigned_session() {
    let mut issue = issue_in(st(REVIEW));
    issue.owner = Some("old-developer".into());
    issue.reviewer = Some("old-reviewer".into());
    issue.qa_owner = Some("old-qa".into());
    let card = super::view::Card::new(&wf(), &issue, false, false);
    assert_eq!(card.assigned.as_deref(), Some("mono-developer-1"));
    let json = serde_json::to_value(&card).unwrap();
    assert_eq!(json["assigned"], "mono-developer-1");
    for old in ["owner", "reviewer", "qa_owner"] {
        assert!(json.get(old).is_none());
    }
    issue.assigned = None;
    let json = serde_json::to_value(super::view::Card::new(&wf(), &issue, false, true)).unwrap();
    assert!(json.get("assigned").is_none());
}

/* REQ-060: AC-30, AC-31: the search query is words only, each quoted and
joined with OR; quotes, operators and keywords are searched as words; too
long, too many words or no word is refused; limit is 1 to 100. */
#[test]
fn builds_search_queries_from_words_only() {
    assert_eq!(
        board::fts_query("login timeout").unwrap(),
        "\"login\" OR \"timeout\""
    );
    for (text, words) in [
        ("\"", None),
        ("foo\"bar", Some("\"foo\" OR \"bar\"")),
        ("a OR", Some("\"a\" OR \"OR\"")),
        ("NOT x", Some("\"NOT\" OR \"x\"")),
        ("NEAR(a b)", Some("\"NEAR\" OR \"a\" OR \"b\"")),
        ("title:x", Some("\"title\" OR \"x\"")),
        ("x*", Some("\"x\"")),
        ("-x", Some("\"x\"")),
        ("^x", Some("\"x\"")),
        ("(x", Some("\"x\"")),
        (
            "'; DROP TABLE issues;--",
            Some("\"DROP\" OR \"TABLE\" OR \"issues\""),
        ),
    ] {
        match words {
            Some(expected) => assert_eq!(board::fts_query(text).unwrap(), expected, "{text}"),
            None => assert!(board::fts_query(text).is_err(), "{text}"),
        }
    }
    assert!(board::fts_query(&"a".repeat(500)).is_ok());
    assert_eq!(
        board::fts_query(&"a".repeat(501)),
        Err(IssueError::Query("at most 500 characters"))
    );
    assert_eq!(
        board::fts_query(&vec!["w"; 33].join(" ")),
        Err(IssueError::Query("at most 32 words"))
    );
    assert!(board::fts_query(&vec!["w"; 32].join(" ")).is_ok());
    assert_eq!(
        board::fts_query("?!..."),
        Err(IssueError::Query("no word to search for"))
    );
    assert_eq!(board::limit(None), Ok(20));
    assert_eq!(board::limit(Some(100)), Ok(100));
    assert!(board::limit(Some(101)).is_err());
    assert!(board::limit(Some(0)).is_err());
}

proptest! {
    /* REQ-060: AC-2: over random move sequences the state is always one of
    the seven, a refused move changes nothing, and closed never changes. */
    #[test]
    fn random_moves_keep_the_state_valid(steps in proptest::collection::vec((0..7usize, any::<bool>()), 0..40)) {
        let mut issue = issue_in(st(DEFINED));
        for (target, meet) in steps {
            let to = all_states()[target].clone();
            let change = if meet { complete(to, issue.state.clone()) } else { go(to, None, "", "") };
            let before = issue.clone();
            match apply_move(&wf(), &issue, &by(reviewer()), change, 5) {
                Ok(next) => {
                    prop_assert_ne!(before.state, st(CLOSED));
                    prop_assert_eq!(next.history.len(), before.history.len() + 1);
                    issue = next;
                }
                Err(_) => prop_assert_eq!(&issue, &before),
            }
            prop_assert!(all_states().contains(&issue.state));
        }
    }

    /* REQ-060: AC-30: any text gives either a refusal or a query of quoted
    alphanumeric words joined by OR. */
    #[test]
    fn any_text_gives_a_quoted_word_query(text in "\\PC{0,80}") {
        if let Ok(query) = board::fts_query(&text) {
            for part in query.split(" OR ") {
                prop_assert!(part.len() >= 3 && part.starts_with('"') && part.ends_with('"'));
                prop_assert!(part[1..part.len() - 1].chars().all(char::is_alphanumeric));
            }
        }
    }
}

/* REQ-060: actual projection serializers preserve detail null versus compact
omission, native identity and release strings, and never expose legacy slots. */
#[test]
fn assigned_projection_wire_preserves_null_and_omission() {
    use super::view::{Card, IssueRow, IssueView, ListRow};
    let workflow = wf();
    let mut issue = issue_in(st(DEFINED));
    issue.owner = Some("legacy-developer".into());
    issue.reviewer = Some("legacy-reviewer".into());
    issue.qa_owner = Some("legacy-qa".into());
    let native = "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    for assigned in [None, Some(native.to_owned())] {
        for release in [None, Some(release::Version::parse("0.8.0").unwrap())] {
            issue.assigned = assigned.clone();
            issue.release = release.clone();
            let detail =
                serde_json::to_value(IssueView::new(&workflow, issue.clone(), false)).unwrap();
            assert_eq!(detail.get("assigned"), Some(&serde_json::json!(assigned)));
            let compact = [
                serde_json::to_value(Card::new(&workflow, &issue, false, false)).unwrap(),
                serde_json::to_value(IssueRow::new(&issue, false, None)).unwrap(),
                serde_json::to_value(ListRow::new(&issue, false, None)).unwrap(),
            ];
            for value in &compact {
                match &assigned {
                    None => assert!(!value.as_object().unwrap().contains_key("assigned")),
                    Some(id) => assert_eq!(value.get("assigned"), Some(&serde_json::json!(id))),
                }
            }
            for value in std::iter::once(&detail).chain(compact.iter()) {
                let object = value.as_object().unwrap();
                for removed in [
                    "owner",
                    "reviewer",
                    "qa_owner",
                    "assigned_session_id",
                    "assigned_name",
                    "assigned_role",
                ] {
                    assert!(
                        !object.contains_key(removed),
                        "unexpected {removed}: {value}"
                    );
                }
                match &release {
                    None => assert!(!object.contains_key("release")),
                    Some(_) => assert_eq!(value.get("release"), Some(&serde_json::json!("0.8.0"))),
                }
            }
        }
    }
}

/* REQ-060: the actual move-assignment boundary distinguishes omitted, null
and string values, rejecting legacy-only and mixed objects rather than ignoring them. */
#[test]
fn move_assignment_wire_distinguishes_keep_clear_and_set() {
    let omitted: fields::Assignees = serde_json::from_value(serde_json::json!({})).unwrap();
    let clear: fields::Assignees =
        serde_json::from_value(serde_json::json!({"assigned":null})).unwrap();
    let set: fields::Assignees = serde_json::from_value(
        serde_json::json!({"assigned":"codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}),
    )
    .unwrap();
    assert_eq!(omitted.assigned, None);
    assert_eq!(clear.assigned, Some(None));
    assert_eq!(
        set.assigned,
        Some(Some("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into()))
    );
    assert_eq!(
        serde_json::to_value(omitted).unwrap(),
        serde_json::json!({})
    );
    assert_eq!(
        serde_json::to_value(clear).unwrap(),
        serde_json::json!({"assigned":null})
    );
    for field in ["owner", "reviewer", "qa_owner"] {
        for mut object in [serde_json::json!({}), serde_json::json!({"assigned":null})] {
            object[field] = serde_json::json!("legacy");
            assert!(serde_json::from_value::<fields::Assignees>(object).is_err());
        }
    }
}
