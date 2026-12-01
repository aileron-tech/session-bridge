//! Release cards (REQ-052): an issue of kind `release` with a version, a
//! fixed lifecycle (planning, frozen, released, closed), the issues linked
//! to it by their `release` field, and the barrier a frozen release puts on
//! the workflow's release state. Pure: no I/O; the store reads the cards and
//! linked issues inside its transaction and writes the plan.
use super::{Change, ChangeKind, Issue, IssueError, Move, MoveContext, Mover, StateId, Verdict};
use crate::workflow::Workflow;
use serde::{Deserialize, Serialize};

/// What an issue is: an ordinary issue, or a release card. Set at creation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Issue,
    Release,
}
impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Issue => "issue",
            Kind::Release => "release",
        }
    }
    pub fn parse(text: &str) -> Result<Kind, IssueError> {
        [Kind::Issue, Kind::Release]
            .into_iter()
            .find(|k| k.as_str() == text)
            .ok_or(IssueError::Field {
                field: "kind",
                limit: "issue or release".into(),
            })
    }
    pub fn is_issue(&self) -> bool {
        *self == Kind::Issue
    }
}

/// A release's version: 1 to 40 of letters, digits and `. - + _`, starting
/// with a letter or digit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(String);
impl Version {
    pub const MAX: usize = 40;
    pub fn parse(text: &str) -> Result<Version, IssueError> {
        let well_formed = (1..=Self::MAX).contains(&text.chars().count())
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c));
        if well_formed {
            Ok(Version(text.to_owned()))
        } else {
            Err(IssueError::Field {
                field: "version",
                limit: format!(
                    "1 to {} letters, digits and . - + _, starting with a letter or digit",
                    Self::MAX
                ),
            })
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Version {
    type Error = String;
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Version::parse(&text).map_err(|e| e.to_string())
    }
}
impl From<Version> for String {
    fn from(version: Version) -> String {
        version.0
    }
}
impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A release card's state: fixed, never the project's workflow (D-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseState {
    Planning,
    Frozen,
    Released,
    Closed,
}
impl ReleaseState {
    pub const ALL: [ReleaseState; 4] = [
        ReleaseState::Planning,
        ReleaseState::Frozen,
        ReleaseState::Released,
        ReleaseState::Closed,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            ReleaseState::Planning => "planning",
            ReleaseState::Frozen => "frozen",
            ReleaseState::Released => "released",
            ReleaseState::Closed => "closed",
        }
    }
    pub fn id(self) -> StateId {
        StateId::parse(self.as_str()).expect("release state ids are valid")
    }
    pub fn of(id: &StateId) -> Option<ReleaseState> {
        Self::ALL.into_iter().find(|s| s.as_str() == id.as_str())
    }
    pub fn is_final(self) -> bool {
        matches!(self, ReleaseState::Released | ReleaseState::Closed)
    }
    /// The moves out of this state (the table of release moves).
    pub fn targets(self) -> &'static [ReleaseState] {
        match self {
            ReleaseState::Planning => &[ReleaseState::Frozen, ReleaseState::Closed],
            ReleaseState::Frozen => &[
                ReleaseState::Planning,
                ReleaseState::Released,
                ReleaseState::Closed,
            ],
            ReleaseState::Released | ReleaseState::Closed => &[],
        }
    }
    /// What a move into this state needs besides its note.
    pub fn needs(self, from: ReleaseState) -> Vec<String> {
        let words: &[&str] = match (from, self) {
            (ReleaseState::Frozen, ReleaseState::Planning) | (_, ReleaseState::Closed) => {
                &["reason"]
            }
            (_, ReleaseState::Released) => &["result PASS", "evidence", "commit"],
            _ => &[],
        };
        words.iter().map(|w| (*w).to_owned()).collect()
    }
}

/// The role that manages releases (D-5), besides root and the user.
pub const MANAGER_ROLE: &str = "project-manager";

/// Whether `mover` may create and move releases (D-5): the user, a session
/// acting as `project-manager`, or the session that holds root (its acting
/// role is root only then).
pub fn is_manager(mover: &Mover) -> bool {
    match mover {
        Mover::User => true,
        Mover::Session { roles, .. } => roles
            .iter()
            .any(|r| r == MANAGER_ROLE || crate::spawn::is_root(Some(r))),
    }
}
fn not_a_manager(what: &str) -> IssueError {
    IssueError::Release(format!(
        "{what} needs a release manager: a {MANAGER_ROLE} session, the session that holds root, or the user"
    ))
}

/// A release card as the rules see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub number: u32,
    pub version: Version,
    pub state: ReleaseState,
}
impl Card {
    /// `issue` as a release card, when it is one.
    pub fn of(issue: &Issue) -> Option<Card> {
        Some(Card {
            number: issue.number,
            version: issue.version.clone()?,
            state: ReleaseState::of(&issue.state)?,
        })
        .filter(|_| issue.kind == Kind::Release)
    }
    fn name(&self) -> String {
        format!("#{} {}", self.number, self.version)
    }
}

/// Resolve the active release from the project's cards (REQ-060).
/// The store supplies the same transaction's project-scoped rows; this
/// function neither changes priorities nor stores a second selection.
pub fn active_release(issues: &[Issue]) -> Result<Card, IssueError> {
    let cards: Vec<(i64, Card)> = issues
        .iter()
        .filter_map(|issue| Card::of(issue).map(|card| (issue.priority, card)))
        .collect();
    let frozen: Vec<Card> = cards
        .iter()
        .filter(|(_, card)| card.state == ReleaseState::Frozen)
        .map(|(_, card)| card.clone())
        .collect();
    match frozen.as_slice() {
        [card] => return Ok(card.clone()),
        [] => {}
        several => {
            return Err(IssueError::Release(format!(
                "Multiple frozen releases prevent active-release selection: {}",
                several
                    .iter()
                    .map(Card::name)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
    }
    let priority = cards
        .iter()
        .filter(|(_, card)| card.state == ReleaseState::Planning)
        .map(|(priority, _)| *priority)
        .min()
        .ok_or_else(|| {
            IssueError::Release("No active release: create a planning release".into())
        })?;
    let planning: Vec<Card> = cards
        .into_iter()
        .filter(|(candidate, card)| *candidate == priority && card.state == ReleaseState::Planning)
        .map(|(_, card)| card)
        .collect();
    match planning.as_slice() {
        [card] => Ok(card.clone()),
        several => Err(IssueError::Release(format!(
            "Planning releases tie at priority {priority}; set a unique release order: {}",
            several
                .iter()
                .map(Card::name)
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// Checks a new issue's kind and version (AC-1): a release needs a valid
/// version no release card of the project uses (`used`, closed ones too)
/// and a release manager; an issue takes no version.
pub fn check_new(
    kind: Kind,
    version: Option<&Version>,
    used: bool,
    mover: &Mover,
) -> Result<(), IssueError> {
    match (kind, version) {
        (Kind::Issue, Some(_)) => Err(IssueError::Field {
            field: "version",
            limit: "only a release has a version".into(),
        }),
        (Kind::Release, None) => Err(IssueError::Field {
            field: "version",
            limit: "a release needs a version".into(),
        }),
        (Kind::Release, Some(v)) if used => Err(IssueError::Field {
            field: "version",
            limit: format!("unused; a release {v} exists"),
        }),
        (Kind::Release, Some(_)) if !is_manager(mover) => Err(not_a_manager("Creating a release")),
        _ => Ok(()),
    }
}

/// What the barrier needs to know about a move into the workflow's release
/// state, read inside the move's transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Barrier {
    pub release_state: Option<StateId>,
    /// The project's frozen release, if any (D-6: at most one).
    pub frozen: Option<Card>,
    /// The release the moving issue is linked to.
    pub own: Option<Card>,
}
impl Barrier {
    /// The barrier for `issue` among the project's release `cards`.
    pub fn of(workflow: &Workflow, issue: &Issue, cards: &[Issue]) -> Barrier {
        let cards: Vec<Card> = cards.iter().filter_map(Card::of).collect();
        Barrier {
            release_state: workflow.release_state().cloned(),
            frozen: cards
                .iter()
                .find(|c| c.state == ReleaseState::Frozen)
                .cloned(),
            own: issue
                .release
                .as_ref()
                .and_then(|v| cards.iter().find(|c| &c.version == v).cloned()),
        }
    }
}

/// Rules 4 to 7: an issue linked to an unreleased release never enters the
/// release state on its own; while a release is frozen no other issue does;
/// a card takes no workflow move and an issue no release state. Pure.
pub fn check_barrier(barrier: &Barrier, issue: &Issue, change: &Move) -> Result<(), IssueError> {
    if issue.kind == Kind::Release {
        return Err(IssueError::Release(format!(
            "#{} is a release: it moves only to planning, frozen, released or closed",
            issue.number
        )));
    }
    if barrier.release_state.as_ref() != Some(&change.to) {
        return Ok(());
    }
    let refuse = |why: String| {
        Err(IssueError::Release(format!(
            "Move {} -> {}: {why}",
            issue.state, change.to
        )))
    };
    if let Some(own) = &barrier.own
        && matches!(own.state, ReleaseState::Planning | ReleaseState::Frozen)
    {
        return refuse(format!("released with {}", own.name()));
    }
    if let Some(frozen) = &barrier.frozen {
        return refuse(format!(
            "waits for the next release ({} is frozen)",
            frozen.name()
        ));
    }
    Ok(())
}

/// Rule 8 (D-10): a move of `issue` out of the release state, when its
/// release is released, is recorded on the card too: its number and the
/// note "#N reopened: <the move's note>". The card stays released. Pure.
pub fn reopened(barrier: &Barrier, issue: &Issue, change: &Move) -> Option<(u32, String)> {
    let release_state = barrier.release_state.as_ref()?;
    let own = barrier.own.as_ref()?;
    (own.state == ReleaseState::Released
        && &issue.state == release_state
        && &change.to != release_state)
        .then(|| {
            (
                own.number,
                format!("#{} reopened: {}", issue.number, change.note),
            )
        })
}

/// Rules 1 to 3 for a change of an issue's link from `from` to `to`
/// (AC-4, AC-5): a link goes to a planning release, from an open issue that
/// is not in the release state, never from a card; leaving a frozen release
/// needs a note and a release manager. Gives the frozen card's number and
/// the note for its history, when it is left. Pure.
pub fn check_link(
    workflow: &Workflow,
    issue: &Issue,
    from: Option<&Card>,
    to: Option<&Card>,
    mover: &Mover,
    note: &str,
) -> Result<Option<(u32, String)>, IssueError> {
    if from.map(|c| c.number) == to.map(|c| c.number) {
        return Ok(None);
    }
    if let Some(to) = to {
        if issue.kind == Kind::Release {
            return Err(IssueError::Release(
                "A release cannot be linked to a release".into(),
            ));
        }
        if to.state != ReleaseState::Planning {
            return Err(IssueError::Release(format!(
                "Release {} is {}: only a planning release takes issues",
                to.name(),
                to.state.as_str()
            )));
        }
        if !workflow.is_open(&issue.state) || workflow.release_state() == Some(&issue.state) {
            return Err(IssueError::Release(format!(
                "#{} is {}: only an open issue not yet released can be linked",
                issue.number, issue.state
            )));
        }
    }
    match from {
        Some(frozen) if frozen.state == ReleaseState::Frozen => {
            let what = format!("Leaving the frozen release {}", frozen.name());
            if note.trim().is_empty() {
                return Err(IssueError::Release(format!("{what} needs a note")));
            }
            if !is_manager(mover) {
                return Err(not_a_manager(&what));
            }
            Ok(Some((
                frozen.number,
                format!("#{} left the release: {note}", issue.number),
            )))
        }
        _ => Ok(None),
    }
}

/// A release move's effect: the card and every issue it changes, each with
/// one new history entry, written together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleasePlan {
    pub card: Issue,
    pub issues: Vec<Issue>,
}

/// What a release move is checked against, read inside its transaction.
pub struct ReleaseContext<'a> {
    pub workflow: &'a Workflow,
    /// The issues linked to the card.
    pub linked: &'a [Issue],
    /// Another frozen release of the project.
    pub other_frozen: Option<Card>,
    pub moving: &'a MoveContext<'a>,
}

/// Checks and plans a move of release `card` (AC-2, AC-3, AC-7, AC-9,
/// AC-10, AC-14). Pure.
pub fn plan_release_move(
    card: &Issue,
    mover: &Mover,
    change: Move,
    at: u64,
    context: &ReleaseContext,
) -> Result<ReleasePlan, IssueError> {
    plan_release_move_with(card, mover, change, at, context, &|_| context.workflow)
}

/// Each linked issue is classified and moved under its own pinned workflow.
pub fn plan_release_move_with<'a>(
    card: &Issue,
    mover: &Mover,
    change: Move,
    at: u64,
    context: &ReleaseContext<'a>,
    workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
) -> Result<ReleasePlan, IssueError> {
    let current = Card::of(card).ok_or(IssueError::NotFound(card.number))?;
    let name = current.name();
    let Some(to) = ReleaseState::of(&change.to) else {
        return Err(IssueError::Release(format!(
            "Release {name} moves only to planning, frozen, released or closed"
        )));
    };
    if !current.state.targets().contains(&to) {
        return Err(IssueError::Release(format!(
            "Release {name}: {} -> {} is not allowed",
            current.state.as_str(),
            to.as_str()
        )));
    }
    if !is_manager(mover) {
        return Err(not_a_manager(&format!("Moving release {name}")));
    }
    super::fields::check_long_text("note", &change.note)?;
    super::fields::check_long_text("evidence", &change.evidence)?;
    super::fields::check_line("commit", &change.commit, super::fields::COMMIT_MAX)?;
    let need = |what: &str| {
        Err(IssueError::Release(format!(
            "Release {name} -> {} needs {what}",
            to.as_str()
        )))
    };
    if change.note.trim().is_empty() {
        return need(if to.needs(current.state).contains(&"reason".to_owned()) {
            "a reason"
        } else {
            "a note"
        });
    }
    let workflow = context.workflow;
    let release_state = workflow.release_state();
    let mut issues = Vec::new();
    match to {
        ReleaseState::Frozen => {
            if release_state.is_none() {
                return need(
                    "a release state: the workflow marks none; mark one on the admin page",
                );
            }
            if context.linked.is_empty() {
                return need("at least one linked issue");
            }
            if let Some(other) = &context.other_frozen {
                return Err(IssueError::Release(format!(
                    "Release {name} cannot freeze: {} is frozen",
                    other.name()
                )));
            }
        }
        ReleaseState::Released => {
            let Some(release_state) = release_state else {
                return need(
                    "a release state: the workflow marks none; mark one on the admin page",
                );
            };
            if change.result != Some(Verdict::Pass) {
                return need("result PASS");
            }
            if change.evidence.trim().is_empty() {
                return need("evidence");
            }
            if change.commit.trim().is_empty() {
                return need("commit");
            }
            // Its issues may all have left it while it was frozen.
            if context.linked.is_empty() {
                return need("at least one linked issue");
            }
            let mut blockers = Vec::new();
            for issue in context
                .linked
                .iter()
                .filter(|i| workflow_for(i).is_open(&i.state))
            {
                let workflow = workflow_for(issue);
                if workflow.release_state() != Some(release_state) {
                    blockers.push(format!(
                        "#{}: pinned release state differs; explicitly adopt a compatible workflow",
                        issue.number
                    ));
                    continue;
                }
                let step = Move {
                    to: release_state.clone(),
                    note: format!("released with {name}"),
                    result: change.result,
                    evidence: change.evidence.clone(),
                    commit: change.commit.clone(),
                };
                if workflow.guard(&issue.state, release_state).is_none() {
                    blockers.push(format!(
                        "#{} ({}): not ready, no move into {release_state}",
                        issue.number, issue.state
                    ));
                    continue;
                }
                match super::apply_move_in(workflow, issue, mover, step, at, context.moving) {
                    Ok(next) => issues.push(next),
                    Err(e) => blockers.push(format!("#{} ({}): {e}", issue.number, issue.state)),
                }
            }
            if !blockers.is_empty() {
                return Err(IssueError::Release(format!(
                    "Release {name} cannot be published: {}",
                    blockers.join("; ")
                )));
            }
        }
        ReleaseState::Closed => {
            for issue in context
                .linked
                .iter()
                .filter(|i| workflow_for(i).is_open(&i.state))
            {
                let mut next = issue.clone();
                next.release = None;
                next.updated_at = at;
                next.history.push(Change {
                    at,
                    who: mover.who(),
                    kind: ChangeKind::Edit,
                    from: None,
                    to: None,
                    result: None,
                    note: format!("release {name} closed: {}", change.note),
                    evidence: String::new(),
                    commit: String::new(),
                });
                issues.push(next);
            }
        }
        ReleaseState::Planning => {}
    }
    let mut next = card.clone();
    next.history.push(Change {
        at,
        who: mover.who(),
        kind: ChangeKind::Move,
        from: Some(card.state.clone()),
        to: Some(to.id()),
        result: change.result,
        note: change.note,
        evidence: change.evidence,
        commit: change.commit,
    });
    next.state = to.id();
    next.updated_at = at;
    Ok(ReleasePlan { card: next, issues })
}

/// A linked issue as a release card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedView {
    pub number: u32,
    pub title: String,
    pub state: StateId,
    pub ready: bool,
}

/// A release card's progress (show_issue, the board's band).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseStatus {
    pub version: Version,
    pub state: ReleaseState,
    pub linked: Vec<LinkedView>,
    /// Linked issues that are closed or one move from the release state.
    pub ready: usize,
    /// Linked issues in the release state.
    pub released: usize,
    /// A released card's linked issues that moved out of the release state
    /// and are open (D-10).
    pub reopened: usize,
    /// What keeps it from being frozen or published.
    pub blockers: Vec<String>,
}

/// The status of release `card` among the project's `issues`. Pure.
pub fn status(workflow: &Workflow, card: &Issue, issues: &[Issue]) -> Option<ReleaseStatus> {
    status_with(workflow, card, issues, &|_| workflow, &|_| true)
}

/// Projection uses the same per-issue snapshots and delivery predicate as publication.
pub fn status_with<'a>(
    workflow: &Workflow,
    card: &Issue,
    issues: &[Issue],
    workflow_for: &dyn Fn(&Issue) -> &'a Workflow,
    delivery_ready: &dyn Fn(&Issue) -> bool,
) -> Option<ReleaseStatus> {
    let current = Card::of(card)?;
    let release_state = workflow.release_state();
    let linked: Vec<&Issue> = issues
        .iter()
        .filter(|i| i.kind == Kind::Issue && i.release.as_ref() == Some(&current.version))
        .collect();
    let is_ready = |i: &Issue| {
        let pinned = workflow_for(i);
        !pinned.is_open(&i.state)
            || (pinned.release_state() == release_state
                && release_state.is_some_and(|rs| pinned.guard(&i.state, rs).is_some())
                && delivery_ready(i))
    };
    let mut blockers = Vec::new();
    if !current.state.is_final() {
        if release_state.is_none() {
            blockers.push("the workflow marks no release state".to_owned());
        }
        if linked.is_empty() {
            blockers.push("no linked issue".to_owned());
        }
        for issue in linked.iter().filter(|i| !is_ready(i)) {
            blockers.push(format!("#{} ({}): not ready", issue.number, issue.state));
        }
    }
    Some(ReleaseStatus {
        version: current.version,
        state: current.state,
        ready: linked.iter().filter(|i| is_ready(i)).count(),
        released: linked
            .iter()
            .filter(|i| release_state == Some(&i.state))
            .count(),
        reopened: if current.state == ReleaseState::Released {
            linked
                .iter()
                .filter(|i| workflow_for(i).is_open(&i.state) && release_state != Some(&i.state))
                .count()
        } else {
            0
        },
        linked: linked
            .iter()
            .map(|i| LinkedView {
                number: i.number,
                title: i.title.clone(),
                state: i.state.clone(),
                ready: is_ready(i),
            })
            .collect(),
        blockers,
    })
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "active_release_tests.rs"]
mod active_release_tests;
