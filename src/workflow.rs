//! A project's issue workflow (REQ-048): its states, the transitions
//! between them and the guard of each. REQ-043's states, moves and exit
//! checks are the default workflow. Pure: no I/O.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The ids of the default workflow's states (REQ-043).
pub mod states {
    pub const DEFINED: &str = "defined";
    pub const IN_PROGRESS: &str = "in-progress";
    pub const REVIEW: &str = "review";
    pub const FIX: &str = "fix";
    pub const QA: &str = "qa";
    pub const RELEASED: &str = "released";
    pub const CLOSED: &str = "closed";
}

/// A state's id: `[a-z][a-z0-9-]{0,31}`. Kept on issues and in their
/// history; never renamed (its label is).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct StateId(String);
impl StateId {
    pub const MAX: usize = 32;
    /// The id `text` names, when it is a valid id.
    pub fn parse(text: &str) -> Option<StateId> {
        let mut chars = text.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && text.len() <= Self::MAX;
        valid.then(|| StateId(text.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for StateId {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        StateId::parse(&text)
            .ok_or_else(|| format!("state id {text:?}: a-z, then up to 31 of a-z, 0-9 and -"))
    }
}
impl From<StateId> for String {
    fn from(id: StateId) -> String {
        id.0
    }
}
impl std::fmt::Display for StateId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A review or QA result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    NotPass,
}
impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::NotPass => "not_pass",
        }
    }
    pub fn parse(text: &str) -> Option<Verdict> {
        [Verdict::Pass, Verdict::NotPass]
            .into_iter()
            .find(|v| v.as_str() == text)
    }
}

/// One state of a workflow. Whether it is final is derived: it has no
/// outgoing transition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateDef {
    pub id: StateId,
    pub label: String,
    /// New issues are created in the start state.
    #[serde(default)]
    pub start: bool,
    /// Open issues are listed by default and keep blocker marks.
    pub open: bool,
    /// Who an issue in this state must be assigned to (REQ-048 A-1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AssignRule>,
    /// The state releases put issues into (REQ-052): at most one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release: bool,
    /// Whether an issue here counts toward its session's work in progress
    /// (REQ-043 A-2 D-B7); `false` marks a wait state. Only open, non-start
    /// states ever count.
    #[serde(default = "counts_wip", skip_serializing_if = "is_counted")]
    pub wip: bool,
}
fn counts_wip() -> bool {
    true
}
fn is_counted(wip: &bool) -> bool {
    *wip
}

/// An issue field that names a session (REQ-048 A-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssigneeField {
    Assigned,
    Owner,
    Reviewer,
    QaOwner,
}
impl AssigneeField {
    pub fn as_str(self) -> &'static str {
        match self {
            AssigneeField::Assigned => "assigned",
            AssigneeField::Owner => "owner",
            AssigneeField::Reviewer => "reviewer",
            AssigneeField::QaOwner => "qa_owner",
        }
    }
}

/// An assignment rule of a state: `field` names a live session of the
/// project acting in one of `roles` (any session when empty).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignRule {
    pub field: AssigneeField,
    #[serde(default)]
    pub roles: Vec<String>,
}
impl AssignRule {
    /// The rule as the board and `show_issue` name it: `qa_owner: qa`.
    pub fn item(&self) -> String {
        if self.roles.is_empty() {
            format!("{}: any session", self.field.as_str())
        } else {
            format!("{}: {}", self.field.as_str(), self.roles.join(", "))
        }
    }
}

/// Where a transition starts: one state, or every open state but its
/// target (`*open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Source {
    State(StateId),
    AnyOpen,
}
impl Source {
    pub const ANY_OPEN: &str = "*open";
}
impl TryFrom<String> for Source {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text == Source::ANY_OPEN {
            Ok(Source::AnyOpen)
        } else {
            StateId::try_from(text).map(Source::State)
        }
    }
}
impl From<Source> for String {
    fn from(source: Source) -> String {
        match source {
            Source::State(id) => id.into(),
            Source::AnyOpen => Source::ANY_OPEN.to_owned(),
        }
    }
}

/// How a move's note is asked for and named in a refusal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteLabel {
    #[default]
    Note,
    Reason,
}
impl NoteLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            NoteLabel::Note => "note",
            NoteLabel::Reason => "reason",
        }
    }
}

/// What a move along a transition needs besides its note.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Guard {
    pub note_label: NoteLabel,
    pub result: Option<Verdict>,
    pub evidence: bool,
    pub commit: bool,
    pub criteria: bool,
    pub owner: bool,
    pub not_owner: bool,
    /// The moving session holds one of these roles; empty means any.
    pub roles: Vec<String>,
}

impl Guard {
    /// What the guard needs, as the board and `show_issue` name it.
    pub fn items(&self) -> Vec<String> {
        let mut items = Vec::new();
        if self.note_label == NoteLabel::Reason {
            items.push("reason".to_owned());
        }
        match self.result {
            Some(Verdict::Pass) => items.push("result PASS".to_owned()),
            Some(Verdict::NotPass) => items.push("result NOT PASS".to_owned()),
            None => {}
        }
        for (on, item) in [
            (self.evidence, "evidence"),
            (self.commit, "commit"),
            (self.criteria, "acceptance criteria"),
            (self.owner, "owner"),
            (self.not_owner, "not owner"),
        ] {
            if on {
                items.push(item.to_owned());
            }
        }
        if !self.roles.is_empty() {
            items.push(format!("roles: {}", self.roles.join(", ")));
        }
        items
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub from: Source,
    pub to: StateId,
    #[serde(default)]
    pub guard: Guard,
}

/// A project's workflow: its states in board order and its transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delivery: Vec<crate::delivery::Step>,
    pub states: Vec<StateDef>,
    pub transitions: Vec<Transition>,
}

impl Workflow {
    pub fn state(&self, id: &StateId) -> Option<&StateDef> {
        self.states.iter().find(|s| &s.id == id)
    }
    /// The state new issues start in (the first marked start).
    pub fn start(&self) -> Option<&StateId> {
        self.states.iter().find(|s| s.start).map(|s| &s.id)
    }
    pub fn is_open(&self, id: &StateId) -> bool {
        self.state(id).is_some_and(|s| s.open)
    }
    /// The state marked `release` (REQ-052), if any.
    pub fn release_state(&self) -> Option<&StateId> {
        self.states.iter().find(|s| s.release).map(|s| &s.id)
    }
    /// The assignment rules of `id` (REQ-048 A-1); none for an unknown id.
    pub fn rules(&self, id: &StateId) -> &[AssignRule] {
        self.state(id).map_or(&[], |s| s.rules.as_slice())
    }
    /// Whether `transition` leads out of `from`. `*open` covers every open
    /// state but its own target.
    fn leaves(&self, transition: &Transition, from: &StateId) -> bool {
        match &transition.from {
            Source::State(id) => id == from,
            Source::AnyOpen => self.is_open(from) && &transition.to != from,
        }
    }
    /// The moves out of `from` with their guards, in transition order; an
    /// explicit transition wins over `*open` for the same pair.
    pub fn targets(&self, from: &StateId) -> Vec<(&StateId, &Guard)> {
        let mut out: Vec<(&StateId, &Guard)> = Vec::new();
        for t in self.transitions.iter().filter(|t| self.leaves(t, from)) {
            let explicit = matches!(t.from, Source::State(_));
            match out.iter().position(|(to, _)| *to == &t.to) {
                Some(i) if explicit => out[i] = (&t.to, &t.guard),
                Some(_) => {}
                None => out.push((&t.to, &t.guard)),
            }
        }
        out
    }
    /// The guard of the move `from -> to`, when the workflow allows it.
    pub fn guard(&self, from: &StateId, to: &StateId) -> Option<&Guard> {
        self.targets(from)
            .into_iter()
            .find(|(t, _)| *t == to)
            .map(|(_, g)| g)
    }
    /// A final state has no move out of it.
    pub fn is_final(&self, id: &StateId) -> bool {
        self.targets(id).is_empty()
    }
}

fn id(text: &str) -> StateId {
    StateId(text.to_owned())
}

/// REQ-043's states, moves and exit checks.
pub fn default_workflow() -> Workflow {
    use states::*;
    let state = |text: &str, label: &str, start: bool, open: bool| StateDef {
        id: id(text),
        label: label.to_owned(),
        start,
        open,
        rules: match text {
            DEFINED => Some("clarify"),
            IN_PROGRESS | FIX => Some("developer"),
            REVIEW => Some("reviewer"),
            QA => Some("qa"),
            RELEASED => Some("project-manager"),
            _ => None,
        }
        .map(|role| {
            vec![AssignRule {
                field: AssigneeField::Assigned,
                roles: vec![role.to_owned()],
            }]
        })
        .unwrap_or_default(),
        // D-14: the default marks `released` as the release state.
        release: text == RELEASED,
        wip: true,
    };
    let from = |text: &str| Source::State(id(text));
    let move_to = |from: Source, to: &str, guard: Guard| Transition {
        from,
        to: id(to),
        guard,
    };
    let pass = Guard {
        result: Some(Verdict::Pass),
        evidence: true,
        ..Guard::default()
    };
    let not_pass = || Guard {
        result: Some(Verdict::NotPass),
        ..Guard::default()
    };
    let reason = || Guard {
        note_label: NoteLabel::Reason,
        ..Guard::default()
    };
    Workflow {
        delivery: Vec::new(),
        states: vec![
            state(DEFINED, "Defined", true, true),
            state(IN_PROGRESS, "In progress", false, true),
            state(REVIEW, "Review", false, true),
            state(FIX, "Fix", false, true),
            state(QA, "QA", false, true),
            state(RELEASED, "Released", false, false),
            state(CLOSED, "Closed", false, false),
        ],
        transitions: vec![
            move_to(
                from(DEFINED),
                IN_PROGRESS,
                Guard {
                    criteria: true,
                    owner: true,
                    ..Guard::default()
                },
            ),
            move_to(from(IN_PROGRESS), REVIEW, Guard::default()),
            move_to(
                from(REVIEW),
                QA,
                Guard {
                    not_owner: true,
                    ..pass.clone()
                },
            ),
            move_to(from(REVIEW), FIX, not_pass()),
            move_to(from(FIX), REVIEW, Guard::default()),
            move_to(
                from(QA),
                RELEASED,
                Guard {
                    commit: true,
                    ..pass
                },
            ),
            move_to(from(QA), FIX, not_pass()),
            move_to(from(RELEASED), FIX, not_pass()),
            move_to(Source::AnyOpen, CLOSED, reason()),
            move_to(from(RELEASED), CLOSED, reason()),
        ],
    }
}

pub const STATES_MAX: usize = 20;
pub const TRANSITIONS_MAX: usize = 80;
pub const LABEL_MAX: usize = 40;
pub const ROLE_MAX: usize = 100;

/// A problem with a workflow, at the state or transition (its index in
/// `transitions`) it concerns. An error refuses a save; a warning does not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<StateId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<usize>,
    /// The assignment rule of `state` it concerns, by its index (A-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<usize>,
}
impl Problem {
    fn general(text: impl Into<String>) -> Self {
        Problem {
            text: text.into(),
            state: None,
            transition: None,
            rule: None,
        }
    }
    fn at_state(id: &StateId, text: impl Into<String>) -> Self {
        Problem {
            text: format!("State {id}: {}", text.into()),
            state: Some(id.clone()),
            transition: None,
            rule: None,
        }
    }
    fn at_rule(id: &StateId, rule: usize, text: impl Into<String>) -> Self {
        Problem {
            rule: Some(rule),
            ..Problem::at_state(id, text)
        }
    }
    fn at_transition(index: usize, t: &Transition, text: impl Into<String>) -> Self {
        Problem {
            text: format!(
                "Transition {} -> {}: {}",
                String::from(t.from.clone()),
                t.to,
                text.into()
            ),
            state: None,
            transition: Some(index),
            rule: None,
        }
    }
}

fn is_plain_line(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || crate::text::is_format(c))
}

/// What validating a workflow found: errors refuse a save, warnings (a
/// role no role has, V-6) do not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub errors: Vec<Problem>,
    pub warnings: Vec<Problem>,
}
impl Checked {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }
}

/// Checks V-1..V-7 (REQ-048, A-1) and reports every problem at once, warnings
/// beside errors. Reachability (V-2..V-4) is computed over the transitions
/// whose endpoints are sound, from every start state, so a structural error
/// hides no other. `known_role` says whether a role name exists. Pure.
pub fn validate(workflow: &Workflow, known_role: &dyn Fn(&str) -> bool) -> Checked {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    // V-5: limits, ids, labels, endpoints.
    if workflow.states.len() > STATES_MAX {
        errors.push(Problem::general(format!("At most {STATES_MAX} states")));
    }
    if workflow.transitions.len() > TRANSITIONS_MAX {
        errors.push(Problem::general(format!(
            "At most {TRANSITIONS_MAX} transitions"
        )));
    }
    for (i, state) in workflow.states.iter().enumerate() {
        let n = state.label.trim().chars().count();
        if n == 0 || n > LABEL_MAX || !is_plain_line(&state.label) {
            errors.push(Problem::at_state(
                &state.id,
                format!("label is 1 to {LABEL_MAX} characters, no control characters"),
            ));
        }
        if workflow.states[..i].iter().any(|s| s.id == state.id) {
            errors.push(Problem::at_state(&state.id, "id is used twice"));
        }
        check_rules(state, known_role, &mut errors, &mut warnings);
        if state.release && workflow.states[..i].iter().any(|s| s.release) {
            errors.push(Problem::at_state(
                &state.id,
                "only one state can be the release state",
            ));
        }
        if state.release && state.start {
            errors.push(Problem::at_state(
                &state.id,
                "the start state cannot be the release state",
            ));
        }
    }
    let known = |id: &StateId| workflow.state(id).is_some();
    // The transitions reachability is computed over.
    let mut sound = Vec::new();
    for (i, t) in workflow.transitions.iter().enumerate() {
        let mut ok = true;
        if let Source::State(from) = &t.from
            && !known(from)
        {
            ok = false;
            errors.push(Problem::at_transition(i, t, format!("no state {from}")));
        }
        if !known(&t.to) {
            ok = false;
            errors.push(Problem::at_transition(i, t, format!("no state {}", t.to)));
        }
        if matches!(&t.from, Source::State(from) if from == &t.to) {
            ok = false;
            errors.push(Problem::at_transition(
                i,
                t,
                "a state cannot move to itself",
            ));
        }
        if workflow.transitions[..i]
            .iter()
            .any(|e| e.from == t.from && e.to == t.to)
        {
            errors.push(Problem::at_transition(i, t, "listed twice"));
        }
        for role in &t.guard.roles {
            let n = role.chars().count();
            if role.trim().is_empty() || n > ROLE_MAX || !is_plain_line(role) {
                errors.push(Problem::at_transition(
                    i,
                    t,
                    format!("a role name is 1 to {ROLE_MAX} characters, no control characters"),
                ));
            } else if !known_role(role) {
                // V-6: a role that no longer exists is allowed.
                warnings.push(Problem::at_transition(
                    i,
                    t,
                    format!("no role {role} exists"),
                ));
            }
        }
        if ok {
            sound.push(t.clone());
        }
    }
    let graph = Workflow {
        delivery: Vec::new(),
        states: workflow.states.clone(),
        transitions: sound,
    };
    // Each id once, in board order (a repeated id is already an error).
    let mut ids: Vec<&StateId> = Vec::new();
    for state in &workflow.states {
        if !ids.contains(&&state.id) {
            ids.push(&state.id);
        }
    }
    // V-1: exactly one start state, and it is open.
    let starts: Vec<&StateDef> = workflow.states.iter().filter(|s| s.start).collect();
    match starts.as_slice() {
        [] => errors.push(Problem::general("No start state")),
        [start] if !start.open => {
            errors.push(Problem::at_state(&start.id, "the start state must be open"));
        }
        [_] => {}
        several => {
            for s in several {
                errors.push(Problem::at_state(&s.id, "only one state can be the start"));
            }
        }
    }
    // V-2: at least one final state.
    let finals: Vec<&StateId> = ids
        .iter()
        .copied()
        .filter(|id| graph.is_final(id))
        .collect();
    if finals.is_empty() {
        errors.push(Problem::general(
            "No final state (a state with no move out)",
        ));
    }
    // V-3: reachable from a start state (with none, "No start state"
    // above says it all); V-4: some final state reachable (with none,
    // "No final state" does).
    let seeds: Vec<&StateId> = starts.iter().map(|s| &s.id).collect();
    let reached = reachable(&graph, &seeds, false);
    let reaches_final = reachable(&graph, &finals, true);
    for id in &ids {
        if !seeds.is_empty() && !reached.contains(id) {
            errors.push(Problem::at_state(id, "not reachable from the start state"));
        }
        if !finals.is_empty() && !reaches_final.contains(id) {
            errors.push(Problem::at_state(
                id,
                "no final state can be reached from it",
            ));
        }
    }
    errors.extend(
        crate::delivery::validate(workflow, known_role)
            .into_iter()
            .map(Problem::general),
    );
    Checked { errors, warnings }
}

/// REQ-060: new configurations use assigned, including the start state.
/// Historical slot variants remain decodable for explicit migration.
fn check_rules(
    state: &StateDef,
    known_role: &dyn Fn(&str) -> bool,
    errors: &mut Vec<Problem>,
    warnings: &mut Vec<Problem>,
) {
    for (i, rule) in state.rules.iter().enumerate() {
        let field = rule.field.as_str();
        if rule.field != AssigneeField::Assigned {
            errors.push(Problem::at_rule(
                &state.id,
                i,
                format!("the legacy rule for {field} is read-only; use assigned"),
            ));
        }
        if state.rules[..i].iter().any(|r| r.field == rule.field) {
            errors.push(Problem::at_rule(
                &state.id,
                i,
                format!("the rule for {field} is listed twice"),
            ));
        }
        for role in &rule.roles {
            let n = role.chars().count();
            if role.trim().is_empty() || n > ROLE_MAX || !is_plain_line(role) {
                errors.push(Problem::at_rule(
                    &state.id,
                    i,
                    format!(
                        "the rule for {field}: a role name is 1 to {ROLE_MAX} characters, no control characters"
                    ),
                ));
            } else if !known_role(role) {
                warnings.push(Problem::at_rule(
                    &state.id,
                    i,
                    format!("the rule for {field}: no role {role} exists"),
                ));
            }
        }
    }
}

/// Convert an active legacy configuration; callers retain its historical snapshot.
/// Empty role lists impose no constraint, while disjoint constraints refuse migration.
pub fn migrate_assigned_rules(workflow: &Workflow) -> Result<Workflow, Vec<Problem>> {
    let mut migrated = workflow.clone();
    let mut errors = Vec::new();
    for state in &mut migrated.states {
        if state.rules.is_empty() {
            continue;
        }
        let mut roles: Option<Vec<String>> = None;
        for rule in &state.rules {
            if rule.roles.is_empty() {
                continue;
            }
            match &mut roles {
                Some(allowed) => allowed.retain(|role| rule.roles.contains(role)),
                None => {
                    let mut allowed = Vec::new();
                    for role in &rule.roles {
                        if !allowed.contains(role) {
                            allowed.push(role.clone());
                        }
                    }
                    roles = Some(allowed);
                }
            }
        }
        if roles.as_ref().is_some_and(Vec::is_empty) {
            errors.push(Problem::at_state(
                &state.id,
                "assignment role constraints have no common role",
            ));
        } else {
            state.rules = vec![AssignRule {
                field: AssigneeField::Assigned,
                roles: roles.unwrap_or_default(),
            }];
        }
    }
    for step in &mut migrated.delivery {
        step.assignee = AssigneeField::Assigned;
    }
    if errors.is_empty() {
        Ok(migrated)
    } else {
        Err(errors)
    }
}

/// The states reachable from `seeds` along the moves, or (`backward`) the
/// states that can reach one of them.
fn reachable<'a>(
    workflow: &'a Workflow,
    seeds: &[&'a StateId],
    backward: bool,
) -> Vec<&'a StateId> {
    let edges: Vec<(&StateId, &StateId)> = workflow
        .states
        .iter()
        .flat_map(|s| {
            workflow
                .targets(&s.id)
                .into_iter()
                .map(move |(to, _)| (&s.id, to))
        })
        .collect();
    let mut seen: Vec<&StateId> = seeds.to_vec();
    let mut queue: Vec<&StateId> = seeds.to_vec();
    while let Some(at) = queue.pop() {
        for &(from, to) in &edges {
            let (here, next) = if backward { (to, from) } else { (from, to) };
            if here == at && !seen.contains(&next) {
                seen.push(next);
                queue.push(next);
            }
        }
    }
    seen
}

/// What saving a workflow does to the issues: the warnings, and for each
/// removed state that holds issues, how many move and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub warnings: Vec<Problem>,
    /// Removed state to the number of its issues that move.
    pub moving: BTreeMap<StateId, usize>,
    targets: BTreeMap<StateId, StateId>,
}
impl Plan {
    /// Where the issues of `state` move, when it is removed.
    pub fn target(&self, state: &StateId) -> Option<&StateId> {
        self.targets.get(state)
    }
}

/// The states `next` removes that hold issues, with how many each holds:
/// what a save of `next` moves (AC-13), mapped or not yet. Pure.
pub fn removed_with_issues(
    next: &Workflow,
    counts: &BTreeMap<StateId, usize>,
) -> BTreeMap<StateId, usize> {
    counts
        .iter()
        .filter(|(id, n)| **n > 0 && next.state(id).is_none())
        .map(|(id, n)| (id.clone(), *n))
        .collect()
}

/// Checks saving `next` over issues counted per state (`counts`): `next`
/// is valid, and every removed state that holds issues has a target state
/// of `next` in `moves` (D-3: no silent move); `moves` names nothing else.
/// Pure.
pub fn plan_change(
    next: &Workflow,
    counts: &BTreeMap<StateId, usize>,
    moves: &BTreeMap<StateId, StateId>,
    known_role: &dyn Fn(&str) -> bool,
) -> Result<Plan, Checked> {
    let Checked {
        mut errors,
        warnings,
    } = validate(next, known_role);
    let removed = removed_with_issues(next, counts);
    let mut targets = BTreeMap::new();
    for (old, &n) in &removed {
        match moves.get(old) {
            None => errors.push(Problem::at_state(
                old,
                format!(
                    "is removed but holds {n} issue{}; choose a state for them",
                    if n == 1 { "" } else { "s" }
                ),
            )),
            Some(to) if next.state(to).is_none() => errors.push(Problem::at_state(
                old,
                format!("its issues cannot move to {to}, which is not a state"),
            )),
            Some(to) => {
                targets.insert(old.clone(), to.clone());
            }
        }
    }
    for old in moves.keys().filter(|old| !removed.contains_key(old)) {
        errors.push(Problem::at_state(
            old,
            "is not a removed state that holds issues; nothing to move",
        ));
    }
    if errors.is_empty() {
        Ok(Plan {
            warnings,
            moving: removed,
            targets,
        })
    } else {
        Err(Checked { errors, warnings })
    }
}

#[cfg(test)]
#[path = "workflow_rules_tests.rs"]
mod rules_tests;
#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
