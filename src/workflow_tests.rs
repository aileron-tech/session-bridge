use super::states::*;
use super::*;
use proptest::prelude::*;
use std::collections::BTreeSet;

fn st(id: &str) -> StateId {
    StateId::parse(id).unwrap()
}
fn state(id: &str, start: bool, open: bool) -> StateDef {
    StateDef {
        id: st(id),
        label: id.to_uppercase(),
        start,
        open,
        rules: Vec::new(),
        release: false,
        wip: true,
    }
}
fn edge(from: &str, to: &str) -> Transition {
    Transition {
        from: Source::State(st(from)),
        to: st(to),
        guard: Guard::default(),
    }
}
/// todo (start) -> doing -> done (final).
fn small() -> Workflow {
    Workflow {
        delivery: Vec::new(),
        states: vec![
            state("todo", true, true),
            state("doing", false, true),
            state("done", false, false),
        ],
        transitions: vec![edge("todo", "doing"), edge("doing", "done")],
    }
}
fn any_role(_: &str) -> bool {
    true
}
fn errors(workflow: &Workflow) -> Vec<Problem> {
    let found = validate(workflow, &any_role);
    assert!(!found.is_valid(), "{workflow:?}");
    found.errors
}
fn texts(problems: &[Problem]) -> Vec<String> {
    problems.iter().map(|p| p.text.clone()).collect()
}

/* REQ-060: the assigned default workflow is valid and its moves and guards
are REQ-043's table, each in board order. */
#[test]
fn the_default_is_req_043s_table() {
    let wf = default_workflow();
    assert_eq!(validate(&wf, &any_role), Checked::default());
    let ids: Vec<&str> = wf.states.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [DEFINED, IN_PROGRESS, REVIEW, FIX, QA, RELEASED, CLOSED]
    );
    assert_eq!(wf.start(), Some(&st(DEFINED)));
    let open: Vec<&str> = ids
        .iter()
        .copied()
        .filter(|id| wf.is_open(&st(id)))
        .collect();
    assert_eq!(open, [DEFINED, IN_PROGRESS, REVIEW, FIX, QA]);
    let moves: Vec<(&str, &str, Vec<String>)> = ids
        .iter()
        .flat_map(|from| {
            let wf = &wf;
            wf.targets(&st(from))
                .into_iter()
                .map(move |(to, g)| (*from, to.as_str(), g.items()))
                .collect::<Vec<_>>()
        })
        .collect();
    let items = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        moves,
        vec![
            (
                DEFINED,
                IN_PROGRESS,
                items(&["acceptance criteria", "owner"])
            ),
            (DEFINED, CLOSED, items(&["reason"])),
            (IN_PROGRESS, REVIEW, items(&[])),
            (IN_PROGRESS, CLOSED, items(&["reason"])),
            (REVIEW, QA, items(&["result PASS", "evidence", "not owner"])),
            (REVIEW, FIX, items(&["result NOT PASS"])),
            (REVIEW, CLOSED, items(&["reason"])),
            (FIX, REVIEW, items(&[])),
            (FIX, CLOSED, items(&["reason"])),
            (QA, RELEASED, items(&["result PASS", "evidence", "commit"])),
            (QA, FIX, items(&["result NOT PASS"])),
            (QA, CLOSED, items(&["reason"])),
            (RELEASED, FIX, items(&["result NOT PASS"])),
            (RELEASED, CLOSED, items(&["reason"])),
        ]
    );
    assert!(wf.is_final(&st(CLOSED)));
    assert!(!wf.is_final(&st(RELEASED)));
}

/* REQ-048: AC-1: a workflow reads and writes as JSON with `*open` as a
source, and unknown fields or bad ids are refused. */
#[test]
fn workflow_json_round_trips_and_refuses_unknown_fields() {
    let wf = default_workflow();
    let json = serde_json::to_value(&wf).unwrap();
    assert_eq!(json["transitions"][8]["from"], "*open");
    assert_eq!(serde_json::from_value::<Workflow>(json).unwrap(), wf);
    let bad = [
        r#"{"states": [{"id": "Todo", "label": "x", "open": true}], "transitions": []}"#,
        r#"{"states": [{"id": "todo", "label": "x", "open": true, "colour": 1}], "transitions": []}"#,
        r#"{"states": [], "transitions": [{"from": "*any", "to": "x"}]}"#,
        r#"{"states": [], "transitions": [{"from": "a", "to": "b", "guard": {"result": "maybe"}}]}"#,
    ];
    for text in bad {
        assert!(serde_json::from_str::<Workflow>(text).is_err(), "{text}");
    }
    let lean = r#"{"states": [{"id": "a", "label": "A", "open": true}], "transitions": [{"from": "a", "to": "b"}]}"#;
    let read: Workflow = serde_json::from_str(lean).unwrap();
    assert!(!read.states[0].start);
    assert_eq!(read.transitions[0].guard, Guard::default());
}

/* REQ-048: AC-1: a state id is a-z, then up to 31 of a-z, 0-9 and -. */
#[test]
fn state_ids_follow_the_pattern() {
    for ok in ["a", "in-progress", "qa2", &"a".repeat(32)] {
        assert!(StateId::parse(ok).is_some(), "{ok}");
    }
    for bad in ["", "A", "1a", "-a", "a_b", "a b", "\u{e9}", &"a".repeat(33)] {
        assert!(StateId::parse(bad).is_none(), "{bad}");
    }
}

/* REQ-048: AC-2: validation reports V-1 (start), V-2 (final), V-3
(reachable), V-4 (no trap) and V-5 (ids, labels, endpoints, limits) with
the state or transition named, all at once. */
#[test]
fn validation_names_each_problem() {
    assert_eq!(validate(&small(), &any_role), Checked::default());

    let mut no_start = small();
    no_start.states[0].start = false;
    assert_eq!(texts(&errors(&no_start)), ["No start state"]);

    let mut two_starts = small();
    two_starts.states[1].start = true;
    let found = errors(&two_starts);
    assert_eq!(
        texts(&found),
        [
            "State todo: only one state can be the start",
            "State doing: only one state can be the start"
        ]
    );
    assert_eq!(found[1].state, Some(st("doing")));

    let mut closed_start = small();
    closed_start.states[0].open = false;
    assert_eq!(
        texts(&errors(&closed_start)),
        ["State todo: the start state must be open"]
    );

    let mut no_final = small();
    no_final.transitions.push(edge("done", "todo"));
    assert_eq!(
        texts(&errors(&no_final)),
        ["No final state (a state with no move out)"]
    );

    let mut unreachable = small();
    unreachable.states.push(state("parked", false, false));
    assert_eq!(
        texts(&errors(&unreachable)),
        ["State parked: not reachable from the start state"]
    );

    let mut self_loop = small();
    self_loop.transitions.push(edge("doing", "doing"));
    assert_eq!(
        texts(&errors(&self_loop)),
        ["Transition doing -> doing: a state cannot move to itself"]
    );

    let mut cycle = small();
    cycle.states.push(state("loop", false, true));
    cycle.transitions.push(edge("todo", "loop"));
    cycle.states.push(state("spin", false, true));
    cycle.transitions.push(edge("loop", "spin"));
    cycle.transitions.push(edge("spin", "loop"));
    assert_eq!(
        texts(&errors(&cycle)),
        [
            "State loop: no final state can be reached from it",
            "State spin: no final state can be reached from it"
        ]
    );

    let mut bad = small();
    bad.states[1].label = " ".into();
    bad.states.push(state("todo", false, true));
    bad.transitions.push(edge("todo", "nowhere"));
    bad.transitions.push(edge("todo", "doing"));
    let found = errors(&bad);
    assert_eq!(
        texts(&found),
        [
            "State doing: label is 1 to 40 characters, no control characters",
            "State todo: id is used twice",
            "Transition todo -> nowhere: no state nowhere",
            "Transition todo -> doing: listed twice",
        ]
    );
    assert_eq!(found[2].transition, Some(2));

    let mut big = small();
    for i in 0..18 {
        big.states.push(state(&format!("s{i}"), false, false));
        big.transitions.push(edge("todo", &format!("s{i}")));
    }
    assert!(texts(&errors(&big)).contains(&"At most 20 states".into()));
    let mut many = small();
    for _ in 0..80 {
        many.transitions.push(edge("todo", "doing"));
    }
    assert!(texts(&errors(&many)).contains(&"At most 80 transitions".into()));
}

/* REQ-048: AC-2: V-6: a role no role has is a warning, not an error; a
role name with control characters is an error. */
#[test]
fn unknown_roles_warn() {
    let mut wf = small();
    wf.transitions[1].guard.roles = vec!["reviewer".into()];
    let Checked { errors, warnings } = validate(&wf, &|r| r == "qa");
    assert_eq!(errors, []);
    assert_eq!(
        texts(&warnings),
        ["Transition doing -> done: no role reviewer exists"]
    );
    assert_eq!(warnings[0].transition, Some(1));
    assert_eq!(validate(&wf, &|r| r == "reviewer"), Checked::default());
    wf.transitions[1].guard.roles = vec!["a\u{7}".into()];
    assert!(!validate(&wf, &any_role).is_valid());
}

/* REQ-048: AC-2: one check reports every problem it can compute: a
transition to an unknown state hides neither an unreachable state nor a
trap (reachability runs over the sound transitions), several start states
do not hide an unreachable one, and warnings come beside errors. */
#[test]
fn a_structural_error_hides_no_other() {
    let wf = Workflow {
        delivery: Vec::new(),
        states: vec![
            state("a", true, true),
            state("l1", false, true),
            state("l2", false, true),
            state("orphan", false, true),
            state("z", false, false),
        ],
        transitions: vec![
            Transition {
                guard: Guard {
                    roles: vec!["gone".into()],
                    ..Guard::default()
                },
                ..edge("a", "z")
            },
            edge("a", "l1"),
            edge("l1", "l2"),
            edge("l2", "l1"),
            edge("orphan", "z"),
            Transition {
                from: Source::State(st("a")),
                to: StateId("nope".into()),
                guard: Guard::default(),
            },
        ],
    };
    let found = validate(&wf, &|_| false);
    assert_eq!(
        texts(&found.errors),
        [
            "Transition a -> nope: no state nope",
            "State l1: no final state can be reached from it",
            "State l2: no final state can be reached from it",
            "State orphan: not reachable from the start state",
        ]
    );
    assert_eq!(
        texts(&found.warnings),
        ["Transition a -> z: no role gone exists"]
    );
    assert_eq!(found.errors[3].state, Some(st("orphan")));
    let checked = plan_change(&wf, &BTreeMap::new(), &BTreeMap::new(), &|_| false).unwrap_err();
    assert_eq!(checked, found);

    let two = Workflow {
        delivery: Vec::new(),
        states: vec![
            state("a", true, true),
            state("b", true, true),
            state("c", false, true),
            state("z", false, false),
        ],
        transitions: vec![edge("a", "z"), edge("b", "z"), edge("c", "z")],
    };
    assert_eq!(
        texts(&errors(&two)),
        [
            "State a: only one state can be the start",
            "State b: only one state can be the start",
            "State c: not reachable from the start state",
        ]
    );
}

/* REQ-048: AC-7: removing a state that holds issues needs a target state
for them; the plan counts what moves; a mapping for anything else is
refused. */
#[test]
fn removing_a_state_with_issues_needs_a_target() {
    let counts = BTreeMap::from([(st("todo"), 1), (st("review"), 2)]);
    let none = BTreeMap::new();
    let refused = plan_change(&small(), &counts, &none, &any_role)
        .unwrap_err()
        .errors;
    assert_eq!(
        texts(&refused),
        ["State review: is removed but holds 2 issues; choose a state for them"]
    );
    assert_eq!(refused[0].state, Some(st("review")));
    assert_eq!(
        removed_with_issues(&small(), &counts),
        BTreeMap::from([(st("review"), 2)])
    );
    let to_doing = BTreeMap::from([(st("review"), st("doing"))]);
    let plan = plan_change(&small(), &counts, &to_doing, &any_role).unwrap();
    assert_eq!(plan.moving, BTreeMap::from([(st("review"), 2)]));
    assert_eq!(plan.target(&st("review")), Some(&st("doing")));
    assert_eq!(plan.target(&st("todo")), None);
    let nowhere = BTreeMap::from([(st("review"), st("gone"))]);
    assert_eq!(
        texts(
            &plan_change(&small(), &counts, &nowhere, &any_role)
                .unwrap_err()
                .errors
        ),
        ["State review: its issues cannot move to gone, which is not a state"]
    );
    let extra = BTreeMap::from([(st("review"), st("doing")), (st("todo"), st("done"))]);
    assert_eq!(
        texts(
            &plan_change(&small(), &counts, &extra, &any_role)
                .unwrap_err()
                .errors
        ),
        ["State todo: is not a removed state that holds issues; nothing to move"]
    );
    let empty = BTreeMap::from([(st("review"), 0)]);
    assert!(plan_change(&small(), &empty, &none, &any_role).is_ok());
}

/// A random small workflow: up to 5 states from a pool of ids (repeats
/// allowed, to reach V-5), random flags and transitions.
fn arb_workflow() -> impl Strategy<Value = Workflow> {
    let ids = ["a", "b", "c", "d", "e"];
    (
        proptest::collection::vec((0..5usize, any::<bool>(), any::<bool>()), 1..=5),
        proptest::collection::vec(
            (proptest::option::weighted(0.85, 0..5usize), 0..5usize),
            0..10,
        ),
    )
        .prop_map(move |(states, edges)| Workflow {
            delivery: Vec::new(),
            states: states
                .iter()
                .map(|&(i, start, open)| state(ids[i], start, open))
                .collect(),
            transitions: edges
                .iter()
                .map(|&(from, to)| Transition {
                    from: from.map_or(Source::AnyOpen, |f| Source::State(st(ids[f]))),
                    to: st(ids[to]),
                    guard: Guard::default(),
                })
                .collect(),
        })
}

/// V-1..V-5 checked naively: an edge matrix, then closure by repetition.
fn naive_valid(wf: &Workflow) -> bool {
    let n = wf.states.len();
    let ids: Vec<&StateId> = wf.states.iter().map(|s| &s.id).collect();
    let unique = (0..n).all(|i| (0..i).all(|j| ids[i] != ids[j]));
    let known = |id: &StateId| ids.contains(&id);
    let endpoints = wf.transitions.iter().all(|t| {
        known(&t.to)
            && match &t.from {
                Source::State(f) => known(f) && f != &t.to,
                Source::AnyOpen => true,
            }
    });
    let distinct = (0..wf.transitions.len()).all(|i| {
        (0..i).all(|j| {
            wf.transitions[i].from != wf.transitions[j].from
                || wf.transitions[i].to != wf.transitions[j].to
        })
    });
    if !(unique && endpoints && distinct) {
        return false;
    }
    let index = |id: &StateId| ids.iter().position(|x| *x == id).unwrap();
    let mut edge = vec![vec![false; n]; n];
    for t in &wf.transitions {
        let to = index(&t.to);
        match &t.from {
            Source::State(f) => edge[index(f)][to] = true,
            Source::AnyOpen => {
                for (s, def) in wf.states.iter().enumerate() {
                    if def.open && s != to {
                        edge[s][to] = true;
                    }
                }
            }
        }
    }
    let starts: Vec<usize> = (0..n).filter(|&i| wf.states[i].start).collect();
    if starts.len() != 1 || !wf.states[starts[0]].open {
        return false;
    }
    let finals: Vec<usize> = (0..n).filter(|&i| !edge[i].iter().any(|&e| e)).collect();
    if finals.is_empty() {
        return false;
    }
    let mut reach = edge.clone();
    for (i, row) in reach.iter_mut().enumerate() {
        row[i] = true;
    }
    for _ in 0..n {
        for i in 0..n {
            for j in 0..n {
                if (0..n).any(|k| reach[i][k] && reach[k][j]) {
                    reach[i][j] = true;
                }
            }
        }
    }
    (0..n).all(|s| reach[starts[0]][s] && finals.iter().any(|&f| reach[s][f]))
}

/// The states a check must name as unreachable (V-3, when there is a
/// start state) and as traps (V-4, when there is a final state), computed
/// naively over the sound transitions: known endpoints, no self loop.
fn naive_reach_problems(wf: &Workflow) -> (BTreeSet<StateId>, BTreeSet<StateId>) {
    let mut ids: Vec<&StateId> = Vec::new();
    for s in &wf.states {
        if !ids.contains(&&s.id) {
            ids.push(&s.id);
        }
    }
    let n = ids.len();
    let index = |id: &StateId| ids.iter().position(|x| *x == id);
    let open = |i: usize| wf.states.iter().find(|s| &s.id == ids[i]).unwrap().open;
    let mut edge = vec![vec![false; n]; n];
    for t in &wf.transitions {
        let Some(to) = index(&t.to) else { continue };
        match &t.from {
            Source::State(f) => {
                if let Some(from) = index(f)
                    && from != to
                {
                    edge[from][to] = true;
                }
            }
            Source::AnyOpen => {
                for (from, row) in edge.iter_mut().enumerate() {
                    if open(from) && from != to {
                        row[to] = true;
                    }
                }
            }
        }
    }
    let mut reach = edge.clone();
    for (i, row) in reach.iter_mut().enumerate() {
        row[i] = true;
    }
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                if reach[i][k] && reach[k][j] {
                    reach[i][j] = true;
                }
            }
        }
    }
    let starts: Vec<usize> = (0..n)
        .filter(|&i| wf.states.iter().any(|s| s.start && &s.id == ids[i]))
        .collect();
    let finals: Vec<usize> = (0..n).filter(|&i| !edge[i].iter().any(|&e| e)).collect();
    let unreachable = (0..n)
        .filter(|&s| !starts.is_empty() && !starts.iter().any(|&a| reach[a][s]))
        .map(|s| ids[s].clone())
        .collect();
    let traps = (0..n)
        .filter(|&s| !finals.is_empty() && !finals.iter().any(|&f| reach[s][f]))
        .map(|s| ids[s].clone())
        .collect();
    (unreachable, traps)
}
/// The states `found` names with `text`.
fn named(found: &[Problem], text: &str) -> BTreeSet<StateId> {
    found
        .iter()
        .filter(|p| p.text.ends_with(text))
        .filter_map(|p| p.state.clone())
        .collect()
}

proptest! {
    /* REQ-048: AC-2: for random workflows, validation passes exactly when
    V-1..V-5 hold, checked by a naive search; and every unreachable state
    and every trap is named, whatever other errors there are. */
    #[test]
    fn validation_matches_a_naive_check(wf in arb_workflow()) {
        let found = validate(&wf, &any_role);
        prop_assert_eq!(found.is_valid(), naive_valid(&wf), "{:?}", wf);
        let (unreachable, traps) = naive_reach_problems(&wf);
        prop_assert_eq!(
            named(&found.errors, "not reachable from the start state"),
            unreachable,
            "{:?}",
            wf
        );
        prop_assert_eq!(
            named(&found.errors, "no final state can be reached from it"),
            traps,
            "{:?}",
            wf
        );
    }
}
