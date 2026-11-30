//! REQ-048 guards: a move along a transition is checked against its guard.
use super::fields::{self, Context};
use super::*;
use crate::workflow::{Guard, NoteLabel, Source, StateDef, Transition, Workflow};

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
/// `a` (start) -> `b` with `guard`; `b` is final.
fn one_step(guard: Guard) -> Workflow {
    let state = |id: &str, start: bool| StateDef {
        id: st(id),
        label: id.into(),
        start,
        open: start,
        rules: Vec::new(),
        release: false,
        wip: true,
    };
    Workflow {
        delivery: Vec::new(),
        states: vec![state("a", true), state("b", false)],
        transitions: vec![Transition {
            from: Source::State(st("a")),
            to: st("b"),
            guard,
        }],
    }
}
fn issue(owner: Option<&str>, criteria: &[&str]) -> Issue {
    let context = Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let new = fields::NewIssue {
        title: "Guarded".into(),
        criteria: criteria.iter().map(|c| (*c).to_owned()).collect(),
        assigned: owner.map(str::to_owned),
        ..fields::NewIssue::default()
    };
    fields::create(1, new, &st("a"), Who::User, 1, &context).unwrap()
}
fn to_b(result: Option<Verdict>, evidence: &str, commit: &str) -> Move {
    Move {
        to: st("b"),
        note: "done".into(),
        result,
        evidence: evidence.into(),
        commit: commit.into(),
    }
}
fn session(name: &str, roles: &[&str]) -> Mover {
    Mover::new(
        Who::Session(name.into()),
        roles.iter().map(|r| (*r).to_owned()).collect(),
    )
}
fn refusal(workflow: &Workflow, issue: &Issue, mover: &Mover, change: &Move) -> String {
    check_move(workflow, issue, mover, change)
        .unwrap_err()
        .to_string()
}

/* REQ-060: AC-3: each guard item refuses a move that misses it, naming the
item, and allows the move that meets it; the note is always needed and
named as the guard's note label. */
#[test]
fn each_guard_item_is_checked_and_named() {
    let dev = session("dev", &[]);
    let full = to_b(Some(Verdict::Pass), "12 passed", "abc123");
    let cases: [(Guard, Issue, Move, &str); 7] = [
        (
            Guard {
                result: Some(Verdict::Pass),
                ..Guard::default()
            },
            issue(None, &[]),
            to_b(Some(Verdict::NotPass), "", ""),
            "result PASS",
        ),
        (
            Guard {
                result: Some(Verdict::NotPass),
                ..Guard::default()
            },
            issue(None, &[]),
            to_b(None, "", ""),
            "result NOT PASS",
        ),
        (
            Guard {
                evidence: true,
                ..Guard::default()
            },
            issue(None, &[]),
            to_b(None, " ", ""),
            "evidence",
        ),
        (
            Guard {
                commit: true,
                ..Guard::default()
            },
            issue(None, &[]),
            to_b(None, "", ""),
            "commit",
        ),
        (
            Guard {
                criteria: true,
                ..Guard::default()
            },
            issue(None, &[]),
            to_b(None, "", ""),
            "acceptance criteria",
        ),
        (
            Guard {
                owner: true,
                ..Guard::default()
            },
            issue(None, &["x"]),
            to_b(None, "", ""),
            "assigned",
        ),
        (
            Guard {
                note_label: NoteLabel::Reason,
                ..Guard::default()
            },
            issue(None, &[]),
            Move {
                note: " ".into(),
                ..to_b(None, "", "")
            },
            "reason",
        ),
    ];
    for (guard, issue, missing, item) in cases {
        let wf = one_step(guard.clone());
        assert_eq!(
            refusal(&wf, &issue, &dev, &missing),
            format!("Move a -> b needs {item}"),
            "{guard:?}"
        );
        let mut met = issue.clone();
        met.assigned = Some("dev".into());
        met.criteria = vec!["x".into()];
        let mut change = full.clone();
        change.result = guard.result;
        assert_eq!(check_move(&wf, &met, &dev, &change), Ok(()), "{guard:?}");
    }
    let plain = one_step(Guard::default());
    let silent = Move {
        note: String::new(),
        ..to_b(None, "", "")
    };
    assert_eq!(
        refusal(&plain, &issue(None, &[]), &dev, &silent),
        "Move a -> b needs note"
    );
}

/* REQ-060: AC-3: a move with no transition is refused naming the pair, and
no move leaves a final state. */
#[test]
fn only_listed_moves_are_allowed() {
    let wf = one_step(Guard::default());
    let mut at_b = issue(None, &[]);
    at_b.state = st("b");
    let back = Move {
        to: st("a"),
        ..to_b(None, "", "")
    };
    assert_eq!(
        refusal(&wf, &at_b, &Mover::User, &back),
        "Move b -> a is not allowed"
    );
    assert!(wf.is_final(&st("b")));
    let moved = apply_move(&wf, &issue(None, &[]), &Mover::User, to_b(None, "", ""), 5).unwrap();
    assert_eq!(
        (
            moved.state.clone(),
            moved.history.last().unwrap().who.clone()
        ),
        (st("b"), Who::User)
    );
}

/* REQ-060: AC-4: the roles guard refuses a session without a listed role,
allows one with it, and never refuses the user; not_owner refuses the
owner only, never another session or the user. */
#[test]
fn roles_and_not_owner_guards() {
    let roles = one_step(Guard {
        roles: vec!["reviewer".into(), "qa".into()],
        ..Guard::default()
    });
    let mut open = issue(Some("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"), &[]);
    open.record_assignment(
        &Roster::new([(
            "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            Some("developer".into()),
        )]),
        Who::User,
        1,
    );
    open.record_author("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", None);
    open.assigned = Some("claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into());
    let change = to_b(None, "", "");
    assert_eq!(
        refusal(
            &roles,
            &open,
            &session("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", &["developer"]),
            &change
        ),
        "Move a -> b needs role: one of reviewer, qa"
    );
    assert_eq!(
        refusal(
            &roles,
            &open,
            &session("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", &[]),
            &change
        ),
        "Move a -> b needs role: one of reviewer, qa"
    );
    for mover in [
        session("claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", &["qa"]),
        Mover::User,
    ] {
        assert_eq!(check_move(&roles, &open, &mover, &change), Ok(()));
    }
    let not_owner = one_step(Guard {
        not_owner: true,
        ..Guard::default()
    });
    assert_eq!(
        refusal(
            &not_owner,
            &open,
            &session("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", &[]),
            &change
        ),
        "Move a -> b: reviewer must not be the owner"
    );
    for mover in [
        session("claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", &[]),
        Mover::User,
    ] {
        assert_eq!(check_move(&not_owner, &open, &mover, &change), Ok(()));
    }
    // The user holds no role, whatever is passed.
    assert_eq!(Mover::new(Who::User, vec!["reviewer".into()]), Mover::User);
}

/* REQ-060: current reassignment cannot erase the developer's identity or satisfy a missing review role. */
#[test]
fn reassignment_preserves_developer_independence_and_role_checks() {
    let workflow = one_step(Guard {
        not_owner: true,
        roles: vec!["reviewer".into()],
        ..Guard::default()
    });
    let mut original = issue(Some("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"), &[]);
    original.record_assignment(
        &Roster::new([(
            "codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            Some("developer".into()),
        )]),
        Who::User,
        1,
    );
    original.record_author("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", None);
    let history = original.assignment_history.clone();
    let context = Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let assigned = fields::edit(
        &original,
        fields::Edit {
            assigned: Some(Some("claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into())),
            ..fields::Edit::default()
        },
        Who::User,
        2,
        &context,
    )
    .unwrap();
    assert_eq!(assigned.assignment_history, history);
    assert_eq!(
        assigned.assigned.as_deref(),
        Some("claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb")
    );
    let change = to_b(None, "", "");
    assert!(
        check_move(
            &workflow,
            &assigned,
            &session("codex:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", &["reviewer"]),
            &change
        )
        .is_err()
    );
    assert_eq!(
        refusal(
            &workflow,
            &assigned,
            &session(
                "claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                &["developer"]
            ),
            &change
        ),
        "Move a -> b needs role: one of reviewer"
    );
    assert_eq!(
        check_move(
            &workflow,
            &assigned,
            &session("claude:bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", &["reviewer"]),
            &change
        ),
        Ok(())
    );
}
