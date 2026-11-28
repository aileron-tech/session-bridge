use super::board::{self, Filter};
use super::fields::{self, Context, Edit, NewIssue};
use super::*;
use proptest::prelude::*;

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
        owner: Some("mono-developer-1".into()),
        ..NewIssue::default()
    }
}
fn issue_in(state: State) -> Issue {
    let mut issue = fields::create(1, new_issue("Fix login"), dev(), 10, &context()).unwrap();
    issue.state = state;
    issue
}
fn go(to: State, result: Option<Verdict>, evidence: &str, commit: &str) -> Move {
    Move {
        to,
        note: "done".into(),
        result,
        evidence: evidence.into(),
        commit: commit.into(),
    }
}
/// A move that meets every check its target can have.
fn complete(to: State, from: State) -> Move {
    let result = match (from, to) {
        (_, State::Fix) => Some(Verdict::NotPass),
        (State::Review, State::Qa) | (State::Qa, State::Released) => Some(Verdict::Pass),
        _ => None,
    };
    go(to, result, "42 passed", "abc123")
}

/* REQ-043: AC-2: each allowed move succeeds when its check is met, and
every other (from, to) pair is refused naming the move with the issue
unchanged. */
#[test]
fn allows_only_the_moves_in_the_table() {
    let allowed = [
        (State::Defined, State::InProgress),
        (State::InProgress, State::Review),
        (State::Review, State::Qa),
        (State::Review, State::Fix),
        (State::Fix, State::Review),
        (State::Qa, State::Released),
        (State::Qa, State::Fix),
        (State::Released, State::Fix),
    ];
    for from in State::ALL {
        for to in State::ALL {
            let issue = issue_in(from);
            let ok =
                allowed.contains(&(from, to)) || (from != State::Closed && to == State::Closed);
            let got = apply_move(&issue, reviewer(), complete(to, from), 20);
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
    assert!(State::Closed.targets().is_empty());
}

/* REQ-043: AC-3: an unmet exit check refuses the move naming the missing
item. */
#[test]
fn names_the_missing_item_of_each_exit_check() {
    let refused = |issue: &Issue, who: Who, change: Move| {
        apply_move(issue, who, change, 20).unwrap_err().to_string()
    };
    let mut bare = issue_in(State::Defined);
    bare.criteria.clear();
    assert!(
        refused(&bare, dev(), go(State::InProgress, None, "", ""))
            .ends_with("needs acceptance criteria")
    );
    let mut ownerless = issue_in(State::Defined);
    ownerless.owner = None;
    assert!(
        refused(&ownerless, dev(), go(State::InProgress, None, "", "")).ends_with("needs owner")
    );
    let review = issue_in(State::Review);
    assert!(
        refused(&review, reviewer(), go(State::Qa, None, "x", "")).ends_with("needs result PASS")
    );
    assert!(
        refused(
            &review,
            reviewer(),
            go(State::Qa, Some(Verdict::NotPass), "x", "")
        )
        .ends_with("needs result PASS")
    );
    assert!(
        refused(
            &review,
            reviewer(),
            go(State::Qa, Some(Verdict::Pass), " ", "")
        )
        .ends_with("needs evidence")
    );
    assert!(
        refused(&review, dev(), go(State::Qa, Some(Verdict::Pass), "x", ""))
            .ends_with("reviewer must not be the owner")
    );
    // The user is never the owner.
    assert!(
        apply_move(
            &review,
            Who::User,
            go(State::Qa, Some(Verdict::Pass), "x", ""),
            20
        )
        .is_ok()
    );
    assert!(
        refused(
            &review,
            reviewer(),
            go(State::Fix, Some(Verdict::Pass), "", "")
        )
        .ends_with("needs result NOT PASS")
    );
    let qa = issue_in(State::Qa);
    assert!(
        refused(
            &qa,
            reviewer(),
            go(State::Released, Some(Verdict::Pass), "", "abc")
        )
        .ends_with("needs evidence")
    );
    assert!(
        refused(
            &qa,
            reviewer(),
            go(State::Released, Some(Verdict::Pass), "ok", "")
        )
        .ends_with("needs commit")
    );
    let mut silent = go(State::Closed, None, "", "");
    silent.note = "  ".into();
    assert!(refused(&qa, reviewer(), silent.clone()).ends_with("needs reason"));
    silent.to = State::Fix;
    silent.result = Some(Verdict::NotPass);
    assert!(refused(&qa, reviewer(), silent).ends_with("needs note"));
}

/* REQ-043: AC-4: a successful create, edit and move each append exactly
one history entry with who, when, from, to, result, note, evidence and
commit; a refused one appends none. */
#[test]
fn appends_one_history_entry_per_change() {
    let created = fields::create(3, new_issue("Search"), dev(), 10, &context()).unwrap();
    assert_eq!(created.history.len(), 1);
    assert_eq!(created.history[0].kind, ChangeKind::Create);
    assert_eq!(
        (created.number, created.priority, created.state),
        (3, 3, State::Defined)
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
    let moved = apply_move(&edited, dev(), go(State::InProgress, None, "", ""), 12).unwrap();
    let entry = moved.history.last().unwrap();
    assert_eq!(moved.history.len(), 3);
    assert_eq!(
        (
            entry.kind,
            entry.from,
            entry.to,
            entry.at,
            entry.note.as_str()
        ),
        (
            ChangeKind::Move,
            Some(State::Defined),
            Some(State::InProgress),
            12,
            "done"
        )
    );
    assert_eq!(moved.version(), 3);
    assert!(apply_move(&moved, dev(), go(State::Qa, None, "", ""), 13).is_err());
    assert!(fields::edit(&moved, Edit::default(), dev(), 13, &context()).is_err());
}

/* REQ-043: AC-5: each field limit refuses the first value outside it and
names the field; text with control or format characters is refused, not
cleaned. */
#[test]
fn refuses_the_first_value_outside_each_limit() {
    let ctx = context();
    let field_of = |new: NewIssue| match fields::create(1, new, dev(), 1, &ctx) {
        Err(IssueError::Field { field, .. }) => field,
        other => panic!("{other:?}"),
    };
    let ok = |new: NewIssue| fields::create(1, new, dev(), 1, &ctx).is_ok();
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
        field_of(with(&|n| n.owner = Some("not-live".into()))),
        "owner"
    );
    assert_eq!(
        field_of(with(&|n| n.reviewer = Some(String::new()))),
        "reviewer"
    );
    let mut issue = issue_in(State::Review);
    assert_eq!(
        apply_move(
            &issue,
            reviewer(),
            go(State::Qa, Some(Verdict::Pass), &"e".repeat(4001), ""),
            2
        )
        .unwrap_err(),
        IssueError::Field {
            field: "evidence",
            limit: "at most 4000 characters".into()
        }
    );
    issue.state = State::Qa;
    assert!(matches!(
        apply_move(
            &issue,
            reviewer(),
            go(State::Released, Some(Verdict::Pass), "e", &"c".repeat(201)),
            2
        ),
        Err(IssueError::Field {
            field: "commit",
            ..
        })
    ));
}

/* REQ-043: AC-6 and AC-13: waits_for naming a missing issue or the issue
itself is refused; the blocker mark is on while the waited-for issue is
open and off after; an owner must be live when set and is kept by name
after. */
#[test]
fn marks_blockers_and_checks_waits_for_and_owners() {
    let ctx = context();
    let one = fields::create(1, new_issue("First"), dev(), 1, &ctx).unwrap();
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
    let mut second = fields::create(2, new_issue("Second"), dev(), 1, &ctx).unwrap();
    for (state, blocked) in [
        (State::Qa, true),
        (State::Released, false),
        (State::Closed, false),
    ] {
        second.state = state;
        let issues = [first.clone(), second.clone()];
        let state_of = |n: u32| issues.iter().find(|i| i.number == n).map(|i| i.state);
        assert_eq!(board::is_blocked(&first, &state_of), blocked, "{state}");
    }
    first.blocker = "waits for the user".into();
    assert!(board::is_blocked(&first, &|_| None));
    let cleared = fields::edit(
        &first,
        Edit {
            owner: Some(None),
            ..Edit::default()
        },
        dev(),
        3,
        &ctx,
    )
    .unwrap();
    assert_eq!(cleared.owner, None);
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
    assert_eq!(renamed.owner.as_deref(), Some("mono-developer-1"));
}

/* REQ-043: AC-14: the default list is open issues in priority, then number
order; state, owner and blocked narrow it; include_closed adds released and
closed; the table escapes | and line breaks. */
#[test]
fn lists_open_issues_in_board_order_with_a_table() {
    let ctx = context();
    let mut issues: Vec<Issue> = (1..=5)
        .map(|n| fields::create(n, new_issue(&format!("Issue {n}")), dev(), 1, &ctx).unwrap())
        .collect();
    issues[0].priority = 9;
    issues[1].state = State::Released;
    issues[2].state = State::Closed;
    issues[3].owner = Some("mono-qa-1".into());
    issues[4].blocker = "a | b\nc".into();
    let numbers = |filter: Filter| -> Vec<u32> {
        board::list(&issues, &filter)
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
            owner: Some("mono-qa-1".into()),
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
            state: Some(State::Released),
            ..Filter::default()
        }),
        Vec::<u32>::new()
    );
    assert_eq!(
        numbers(Filter {
            state: Some(State::Released),
            include_closed: true,
            ..Filter::default()
        }),
        [2]
    );
    let rows: Vec<_> = board::list(&issues, &Filter::default())
        .into_iter()
        .map(|(i, blocked)| super::view::IssueRow::new(i, blocked, None))
        .collect();
    let table = board::table(&rows);
    let lines: Vec<&str> = table.lines().collect();
    assert_eq!(lines[0], "| issue | state | owner | next step | blocker |");
    assert_eq!(lines.len(), 5, "{table}");
    assert_eq!(
        lines[3],
        "| #5 Issue 5 | defined | mono-developer-1 |  | a \\| b\\nc |"
    );
}

/* REQ-043: AC-30, AC-31: the search query is words only, each quoted and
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
    /* REQ-043: AC-2: over random move sequences the state is always one of
    the seven, a refused move changes nothing, and closed never changes. */
    #[test]
    fn random_moves_keep_the_state_valid(steps in proptest::collection::vec((0..7usize, any::<bool>()), 0..40)) {
        let mut issue = issue_in(State::Defined);
        for (target, meet) in steps {
            let to = State::ALL[target];
            let change = if meet { complete(to, issue.state) } else { go(to, None, "", "") };
            let before = issue.clone();
            match apply_move(&issue, reviewer(), change, 5) {
                Ok(next) => {
                    prop_assert_ne!(before.state, State::Closed);
                    prop_assert_eq!(next.history.len(), before.history.len() + 1);
                    issue = next;
                }
                Err(_) => prop_assert_eq!(&issue, &before),
            }
            prop_assert!(State::ALL.contains(&issue.state));
        }
    }

    /* REQ-043: AC-30: any text gives either a refusal or a query of quoted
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
