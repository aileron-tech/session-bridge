use super::*;
use crate::issues::{Roster, Who, fields};
use crate::workflow::{default_workflow, states::*};
use proptest::prelude::*;

/* REQ-060: release lifecycle tests use an explicit custom workflow; phase-role enforcement has dedicated coverage. */
fn release_workflow() -> Workflow {
    let mut workflow = default_workflow();
    for state in &mut workflow.states {
        state.rules.clear();
    }
    workflow
}

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}
fn new_issue(number: u32, state: &str, release: Option<&str>) -> Issue {
    let context = fields::Context {
        exists: &|_| false,
        live: &|_| true,
    };
    let new = fields::NewIssue {
        title: format!("Issue {number}"),
        criteria: vec!["works".into()],
        assigned: Some("mono-developer-1".into()),
        ..fields::NewIssue::default()
    };
    let mut issue = fields::create(number, new, &st(DEFINED), Who::User, 1, &context).unwrap();
    issue.state = st(state);
    issue.release = release.map(v);
    issue
}
fn card(number: u32, version: &str, state: ReleaseState) -> Issue {
    let mut card = new_issue(number, DEFINED, None);
    card.kind = Kind::Release;
    card.version = Some(v(version));
    card.state = state.id();
    card
}
fn step(to: &str) -> Move {
    Move {
        to: st(to),
        note: "next".into(),
        result: None,
        evidence: String::new(),
        commit: String::new(),
    }
}
fn publish() -> Move {
    Move {
        result: Some(Verdict::Pass),
        evidence: "all green".into(),
        commit: "abc123".into(),
        ..step("released")
    }
}
fn session(roles: &[&str]) -> Mover {
    Mover::Session {
        name: "mono-pm-1".into(),
        roles: roles.iter().map(|r| (*r).to_owned()).collect(),
    }
}
fn plan(
    card: &Issue,
    mover: &Mover,
    change: Move,
    linked: &[Issue],
    other_frozen: Option<Card>,
) -> Result<ReleasePlan, String> {
    plan_on(
        &release_workflow(),
        card,
        mover,
        change,
        linked,
        other_frozen,
    )
}
fn plan_on(
    workflow: &Workflow,
    card: &Issue,
    mover: &Mover,
    change: Move,
    linked: &[Issue],
    other_frozen: Option<Card>,
) -> Result<ReleasePlan, String> {
    let roster = Roster::default();
    let moving = MoveContext { roster: &roster };
    let context = ReleaseContext {
        workflow,
        linked,
        other_frozen,
        moving: &moving,
    };
    plan_release_move(card, mover, change, 5, &context).map_err(|e| e.to_string())
}

/* REQ-052: AC-1: a release needs a valid, unused version (a closed
release's too) and a release manager; an issue takes no version; each
refusal names the field. */
#[test]
fn a_release_needs_a_fresh_valid_version() {
    for bad in ["", "-1", "1.0 beta", &"9".repeat(41)] {
        assert!(Version::parse(bad).is_err(), "{bad:?}");
    }
    for good in ["0.6.2", "1.0.0-rc.1+build_7", "v2"] {
        assert_eq!(v(good).as_str(), good);
    }
    let user = Mover::User;
    assert_eq!(
        check_new(Kind::Release, Some(&v("1.0")), false, &user),
        Ok(())
    );
    assert_eq!(check_new(Kind::Issue, None, false, &user), Ok(()));
    let refused = |kind, version: Option<&Version>, used| {
        check_new(kind, version, used, &user)
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refused(Kind::Release, None, false),
        "version: a release needs a version"
    );
    assert_eq!(
        refused(Kind::Issue, Some(&v("1.0")), false),
        "version: only a release has a version"
    );
    assert_eq!(
        refused(Kind::Release, Some(&v("1.0")), true),
        "version: unused; a release 1.0 exists"
    );
}

/* REQ-052: AC-2, AC-3, AC-10: release moves follow the table, by release
managers only (project-manager, the root holder, the user); a freeze needs
a linked issue and no other frozen release; unfreezing and closing need a
reason; released and closed are final. */
#[test]
fn release_moves_follow_the_table() {
    let planning = card(9, "1.0", ReleaseState::Planning);
    let linked = [new_issue(1, QA, Some("1.0"))];
    let freeze = step("frozen");
    assert_eq!(
        plan(&planning, &Mover::User, freeze.clone(), &[], None).unwrap_err(),
        "Release #9 1.0 -> frozen needs at least one linked issue"
    );
    let other = Card {
        number: 8,
        version: v("0.9"),
        state: ReleaseState::Frozen,
    };
    assert_eq!(
        plan(
            &planning,
            &Mover::User,
            freeze.clone(),
            &linked,
            Some(other)
        )
        .unwrap_err(),
        "Release #9 1.0 cannot freeze: #8 0.9 is frozen"
    );
    let frozen = plan(&planning, &Mover::User, freeze.clone(), &linked, None).unwrap();
    assert_eq!(frozen.card.state, ReleaseState::Frozen.id());
    assert!(frozen.issues.is_empty());
    assert_eq!(frozen.card.history.last().unwrap().kind, ChangeKind::Move);

    // AC-10: who may.
    for (mover, ok) in [
        (session(&["project-manager"]), true),
        (session(&["root"]), true),
        (session(&["developer"]), false),
        (session(&[]), false),
    ] {
        let result = plan(&planning, &mover, freeze.clone(), &linked, None);
        assert_eq!(result.is_ok(), ok, "{mover:?}: {result:?}");
        if !ok {
            assert!(result.unwrap_err().contains("needs a release manager"));
        }
    }

    let frozen_card = card(9, "1.0", ReleaseState::Frozen);
    let no_reason = Move {
        note: " ".into(),
        ..step("planning")
    };
    assert_eq!(
        plan(&frozen_card, &Mover::User, no_reason, &linked, None).unwrap_err(),
        "Release #9 1.0 -> planning needs a reason"
    );
    assert!(plan(&frozen_card, &Mover::User, step("planning"), &linked, None).is_ok());
    assert_eq!(
        plan(&planning, &Mover::User, publish(), &linked, None).unwrap_err(),
        "Release #9 1.0: planning -> released is not allowed"
    );
    for done in [ReleaseState::Released, ReleaseState::Closed] {
        assert!(done.targets().is_empty());
        assert!(
            plan(
                &card(9, "1.0", done),
                &Mover::User,
                step("planning"),
                &linked,
                None
            )
            .is_err()
        );
    }
    assert!(
        plan(&planning, &Mover::User, step("qa"), &linked, None)
            .unwrap_err()
            .contains("moves only to planning, frozen, released or closed")
    );
}

/* REQ-052: AC-4, AC-5: a link goes to a planning release from an open
issue not in the release state, never from a card; leaving a frozen release
needs a note and a release manager, and gives the note for the card's
history; leaving a planning release is an ordinary edit. */
#[test]
fn links_follow_the_freeze_rules() {
    let workflow = release_workflow();
    let at = |state| Card {
        number: 9,
        version: v("1.0"),
        state,
    };
    let open = new_issue(1, IN_PROGRESS, None);
    let user = Mover::User;
    assert_eq!(
        check_link(
            &workflow,
            &open,
            None,
            Some(&at(ReleaseState::Planning)),
            &user,
            ""
        ),
        Ok(None)
    );
    for state in [
        ReleaseState::Frozen,
        ReleaseState::Released,
        ReleaseState::Closed,
    ] {
        assert_eq!(
            check_link(&workflow, &open, None, Some(&at(state)), &user, "")
                .unwrap_err()
                .to_string(),
            format!(
                "Release #9 1.0 is {}: only a planning release takes issues",
                state.as_str()
            )
        );
    }
    for state in [CLOSED, RELEASED] {
        assert!(
            check_link(
                &workflow,
                &new_issue(1, state, None),
                None,
                Some(&at(ReleaseState::Planning)),
                &user,
                ""
            )
            .is_err()
        );
    }
    let a_card = card(2, "0.9", ReleaseState::Planning);
    assert!(
        check_link(
            &workflow,
            &a_card,
            None,
            Some(&at(ReleaseState::Planning)),
            &user,
            ""
        )
        .unwrap_err()
        .to_string()
        .contains("cannot be linked")
    );

    // Leaving releases.
    let linked = new_issue(1, IN_PROGRESS, Some("1.0"));
    let frozen = at(ReleaseState::Frozen);
    assert_eq!(
        check_link(
            &workflow,
            &linked,
            Some(&at(ReleaseState::Planning)),
            None,
            &session(&[]),
            ""
        ),
        Ok(None)
    );
    assert_eq!(
        check_link(&workflow, &linked, Some(&frozen), None, &user, "")
            .unwrap_err()
            .to_string(),
        "Leaving the frozen release #9 1.0 needs a note"
    );
    assert!(
        check_link(
            &workflow,
            &linked,
            Some(&frozen),
            None,
            &session(&["developer"]),
            "late"
        )
        .unwrap_err()
        .to_string()
        .contains("needs a release manager")
    );
    assert_eq!(
        check_link(
            &workflow,
            &linked,
            Some(&frozen),
            None,
            &session(&["project-manager"]),
            "late"
        ),
        Ok(Some((9, "#1 left the release: late".to_owned())))
    );
}

/* REQ-052: AC-6, AC-14 (rules 4 to 7): a linked issue never enters the
release state on its own; an unlinked one cannot while another release is
frozen; without a frozen release it can; a card takes no workflow move;
without a release state nothing is barred. */
#[test]
fn the_barrier_guards_the_release_state() {
    let workflow = release_workflow();
    let cards = [
        card(8, "0.9", ReleaseState::Frozen),
        card(9, "1.0", ReleaseState::Planning),
    ];
    let barred = |issue: &Issue, cards: &[Issue]| {
        check_barrier(
            &Barrier::of(&workflow, issue, cards),
            issue,
            &step(RELEASED),
        )
        .map_err(|e| e.to_string())
    };
    assert_eq!(
        barred(&new_issue(1, QA, Some("1.0")), &cards).unwrap_err(),
        "Move qa -> released: released with #9 1.0"
    );
    assert_eq!(
        barred(&new_issue(1, QA, None), &cards).unwrap_err(),
        "Move qa -> released: waits for the next release (#8 0.9 is frozen)"
    );
    assert_eq!(barred(&new_issue(1, QA, None), &cards[1..]), Ok(()));
    let into_fix = step(FIX);
    let issue = new_issue(1, QA, Some("1.0"));
    assert_eq!(
        check_barrier(&Barrier::of(&workflow, &issue, &cards), &issue, &into_fix),
        Ok(())
    );
    assert!(
        check_barrier(&Barrier::default(), &cards[1], &step(QA))
            .unwrap_err()
            .to_string()
            .contains("is a release")
    );

    // AC-14: no release state: no barrier, and no freeze.
    let mut unmarked = release_workflow();
    for state in &mut unmarked.states {
        state.release = false;
    }
    let issue = new_issue(1, QA, None);
    assert_eq!(
        check_barrier(
            &Barrier::of(&unmarked, &issue, &cards),
            &issue,
            &step(RELEASED)
        ),
        Ok(())
    );
    assert!(
        plan_on(
            &unmarked,
            &cards[1],
            &Mover::User,
            step("frozen"),
            &[issue],
            None
        )
        .unwrap_err()
        .contains("the workflow marks none")
    );
}

/* REQ-052: AC-7: publishing is refused, listing every linked issue that
is not ready or whose guard into the release state fails; otherwise the
card and every linked open issue move together, each with the publish's
result, evidence and commit; closed linked issues stay closed. */
#[test]
fn publishing_moves_every_ready_issue_or_none() {
    let frozen = card(9, "1.0", ReleaseState::Frozen);
    let ready = new_issue(1, QA, Some("1.0"));
    let gone = new_issue(3, CLOSED, Some("1.0"));
    let early = new_issue(2, IN_PROGRESS, Some("1.0"));
    let refused = plan(
        &frozen,
        &Mover::User,
        publish(),
        &[ready.clone(), early, gone.clone()],
        None,
    )
    .unwrap_err();
    assert_eq!(
        refused,
        "Release #9 1.0 cannot be published: #2 (in-progress): not ready, no move into released"
    );
    let no_commit = Move {
        commit: String::new(),
        ..publish()
    };
    assert_eq!(
        plan(
            &frozen,
            &Mover::User,
            no_commit,
            std::slice::from_ref(&ready),
            None
        )
        .unwrap_err(),
        "Release #9 1.0 -> released needs commit"
    );
    let done = plan(&frozen, &Mover::User, publish(), &[ready, gone], None).unwrap();
    assert_eq!(done.card.state, ReleaseState::Released.id());
    assert_eq!(done.issues.len(), 1, "the closed issue stays as it is");
    let moved = &done.issues[0];
    assert_eq!(moved.state, st(RELEASED));
    let entry = moved.history.last().unwrap();
    assert_eq!(
        (
            entry.note.as_str(),
            entry.result,
            entry.evidence.as_str(),
            entry.commit.as_str()
        ),
        (
            "released with #9 1.0",
            Some(Verdict::Pass),
            "all green",
            "abc123"
        )
    );
}

/* REQ-052: AC-2, AC-7: a frozen release whose issues all left it cannot
be published; it can be unfrozen or closed. */
#[test]
fn an_empty_frozen_release_cannot_be_published() {
    let frozen = card(9, "1.0", ReleaseState::Frozen);
    assert_eq!(
        plan(&frozen, &Mover::User, publish(), &[], None).unwrap_err(),
        "Release #9 1.0 -> released needs at least one linked issue"
    );
    assert!(plan(&frozen, &Mover::User, step("planning"), &[], None).is_ok());
    assert!(plan(&frozen, &Mover::User, step("closed"), &[], None).is_ok());
}

/* REQ-052: AC-9: closing a release clears the link of its open issues with
one history entry each; released and closed issues keep the link. */
#[test]
fn closing_a_release_unlinks_its_open_issues() {
    let frozen = card(9, "1.0", ReleaseState::Frozen);
    let open = new_issue(1, IN_PROGRESS, Some("1.0"));
    let shipped = new_issue(2, RELEASED, Some("1.0"));
    let close = Move {
        note: "dropped".into(),
        ..step("closed")
    };
    let done = plan(&frozen, &Mover::User, close, &[open.clone(), shipped], None).unwrap();
    assert_eq!(done.card.state, ReleaseState::Closed.id());
    assert_eq!(done.issues.len(), 1);
    let cleared = &done.issues[0];
    assert_eq!((cleared.number, cleared.release.clone()), (1, None));
    assert_eq!(cleared.history.len(), open.history.len() + 1);
    assert_eq!(
        cleared.history.last().unwrap().note,
        "release #9 1.0 closed: dropped"
    );
}

/* REQ-052: AC-15 (data): a card's status counts its ready and released
issues and names what blocks it. */
#[test]
fn a_release_status_counts_its_issues() {
    let workflow = release_workflow();
    let planning = card(9, "1.0", ReleaseState::Planning);
    let issues = [
        planning.clone(),
        new_issue(1, QA, Some("1.0")),
        new_issue(2, IN_PROGRESS, Some("1.0")),
        new_issue(3, RELEASED, Some("1.0")),
        new_issue(4, QA, None),
    ];
    let status = status(&workflow, &planning, &issues).unwrap();
    assert_eq!(
        (status.linked.len(), status.ready, status.released),
        (3, 2, 1)
    );
    assert_eq!(status.blockers, ["#2 (in-progress): not ready"]);
    assert!(super::status(&workflow, &issues[1], &issues).is_none());
}

/* REQ-052: AC-8a (D-10, rule 8): an issue of a released release that moves
out of the release state is recorded on the card ("#N reopened: <note>"),
which stays released, and counted as reopened; back in the release state it
counts as released again; other moves record nothing. */
#[test]
fn a_reopened_issue_is_recorded_on_its_released_card() {
    let workflow = release_workflow();
    let shipped = card(9, "1.0", ReleaseState::Released);
    let issue = new_issue(1, RELEASED, Some("1.0"));
    let cards = [shipped.clone()];
    let barrier = Barrier::of(&workflow, &issue, &cards);
    let back = Move {
        note: "regression".into(),
        result: Some(Verdict::NotPass),
        ..step(FIX)
    };
    assert_eq!(
        reopened(&barrier, &issue, &back),
        Some((9, "#1 reopened: regression".to_owned()))
    );
    // Not from the release state, or not a released card: nothing.
    let in_qa = new_issue(1, QA, Some("1.0"));
    assert_eq!(
        reopened(&Barrier::of(&workflow, &in_qa, &cards), &in_qa, &step(FIX)),
        None
    );
    let planned = [card(9, "1.0", ReleaseState::Planning)];
    assert_eq!(
        reopened(&Barrier::of(&workflow, &issue, &planned), &issue, &back),
        None
    );

    let counts = |state: &str| {
        let issues = [
            shipped.clone(),
            new_issue(1, state, Some("1.0")),
            new_issue(2, RELEASED, Some("1.0")),
        ];
        let s = status(&workflow, &shipped, &issues).unwrap();
        (s.released, s.reopened)
    };
    assert_eq!(counts(FIX), (1, 1));
    assert_eq!(counts(RELEASED), (2, 0));
    assert_eq!(counts(CLOSED), (1, 0));
}

/// One step of a random project: link, move, or a release move.
#[derive(Debug, Clone)]
enum Op {
    Link(usize, Option<usize>),
    Move(usize, usize),
    Release(usize, usize),
}
fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0..4usize, proptest::option::of(0..2usize)).prop_map(|(i, c)| Op::Link(i, c)),
        (0..4usize, 0..7usize).prop_map(|(i, s)| Op::Move(i, s)),
        (0..2usize, 0..4usize).prop_map(|(c, s)| Op::Release(c, s)),
    ]
}

proptest! {
    /* REQ-052: AC-8: for random projects and random links and moves, no
    issue enters the release state while a release it is not linked to is
    frozen, no issue linked to an unreleased release is in the release
    state, and a release is published only with all its linked issues in
    the release state or closed. */
    #[test]
    fn the_barrier_holds_for_any_sequence(ops in proptest::collection::vec(op(), 1..60)) {
        let workflow = release_workflow();
        let roster = Roster::default();
        let moving = MoveContext { roster: &roster };
        let mut issues: Vec<Issue> = (1..=4).map(|n| new_issue(n, DEFINED, None)).collect();
        let mut cards = vec![
            card(5, "1.0", ReleaseState::Planning),
            card(6, "2.0", ReleaseState::Planning),
        ];
        let release_state = st(RELEASED);
        let states: Vec<StateId> = workflow.states.iter().map(|s| s.id.clone()).collect();
        for op in ops {
            match op {
                Op::Link(i, c) => {
                    let issue = &issues[i];
                    let from = issue.release.as_ref().and_then(|v| {
                        cards.iter().filter_map(Card::of).find(|c| &c.version == v)
                    });
                    let to = c.and_then(|c| Card::of(&cards[c]));
                    if check_link(&workflow, issue, from.as_ref(), to.as_ref(), &Mover::User, "moved").is_ok() {
                        issues[i].release = to.map(|c| c.version);
                    }
                }
                Op::Move(i, s) => {
                    let to = states[s].clone();
                    let change = Move {
                        result: Some(if to.as_str() == FIX { Verdict::NotPass } else { Verdict::Pass }),
                        evidence: "ran".into(),
                        commit: "c1".into(),
                        ..step(to.as_str())
                    };
                    let frozen_before = cards.iter().filter_map(Card::of)
                        .find(|c| c.state == ReleaseState::Frozen);
                    let barrier = Barrier::of(&workflow, &issues[i], &cards);
                    if check_barrier(&barrier, &issues[i], &change).is_ok()
                        && let Ok(next) = super::super::apply_move_in(&workflow, &issues[i], &Mover::User, change, 2, &moving)
                    {
                        if next.state == release_state {
                            prop_assert!(frozen_before.is_none(), "entered while a release is frozen");
                        }
                        issues[i] = next;
                    }
                }
                Op::Release(c, s) => {
                    let to = ReleaseState::ALL[s];
                    let version = cards[c].version.clone();
                    let linked: Vec<Issue> = issues.iter()
                        .filter(|i| i.release == version).cloned().collect();
                    let other_frozen = cards.iter().enumerate()
                        .filter(|(k, _)| *k != c)
                        .filter_map(|(_, card)| Card::of(card))
                        .find(|card| card.state == ReleaseState::Frozen);
                    let change = Move {
                        note: "step".into(),
                        result: Some(Verdict::Pass),
                        evidence: "ran".into(),
                        commit: "c1".into(),
                        ..step(to.as_str())
                    };
                    let context = ReleaseContext { workflow: &workflow, linked: &linked, other_frozen, moving: &moving };
                    if let Ok(done) = plan_release_move(&cards[c], &Mover::User, change, 3, &context) {
                        cards[c] = done.card;
                        for next in done.issues {
                            let at = issues.iter().position(|i| i.number == next.number).unwrap();
                            issues[at] = next;
                        }
                        if to == ReleaseState::Released {
                            prop_assert!(issues.iter().filter(|i| i.release == version)
                                .all(|i| i.state == release_state || !workflow.is_open(&i.state)));
                        }
                    }
                }
            }
            prop_assert!(cards.iter().filter(|c| c.state == ReleaseState::Frozen.id()).count() <= 1);
            // After publish each linked issue is released, closed or
            // counted reopened (D-10).
            let mut all = cards.clone();
            all.extend(issues.iter().cloned());
            for card in cards.iter().filter(|c| c.state == ReleaseState::Released.id()) {
                let s = status(&workflow, card, &all).unwrap();
                let closed = s.linked.iter()
                    .filter(|l| !workflow.is_open(&l.state) && l.state != release_state)
                    .count();
                prop_assert_eq!(s.released + s.reopened + closed, s.linked.len());
            }
            for issue in &issues {
                let own = issue.release.as_ref().and_then(|v| {
                    cards.iter().filter_map(Card::of).find(|c| &c.version == v)
                });
                if own.is_some_and(|c| !c.state.is_final()) {
                    prop_assert_ne!(&issue.state, &release_state, "{:?}", issue.number);
                }
            }
        }
    }
}
