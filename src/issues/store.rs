//! A project's issues in `issues.db` (REQ-043 Storage and Search) and their
//! workflow (REQ-048): schema v1, its v2, v3 and v4 migrations and their queries. Every change is one `BEGIN IMMEDIATE` transaction:
//! the issue row, one appended history row and the search index (kept by
//! triggers) change together or not at all. History rows are append-only
//! (triggers refuse UPDATE and DELETE). Infrastructure; the checks are the
//! pure domain's.
use super::board::{self, Filter};
use super::fields::{self, Context, Edit, NewIssue};
use super::release::{self, Barrier, Kind, ReleaseContext, ReleaseState, Version};
use super::{
    Change, ChangeKind, Issue, IssueError, Move, Mover, Roster, StateId, Verdict, Who, working,
};
use crate::project_store::{self, StoreError};
use crate::workflow::{self, Checked, Plan, Problem, Workflow, default_workflow};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;
use std::path::Path;
use thiserror::Error;

#[path = "store_delivery.rs"]
mod delivery_store;
pub use delivery_store::Handoff;
#[path = "store_assignment.rs"]
mod assignment_store;
#[cfg(test)]
#[path = "assignment_store_tests.rs"]
mod assignment_tests;

pub const FILE: &str = "issues.db";

/// Schema v1.
pub const SCHEMA_V1: &str = r#"
CREATE TABLE issues (
    number INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    criteria TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('defined','in-progress','review','fix','qa','released','closed')),
    owner TEXT,
    reviewer TEXT,
    qa_owner TEXT,
    next_step TEXT NOT NULL,
    blocker TEXT NOT NULL,
    waits_for INTEGER REFERENCES issues(number),
    priority INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    number INTEGER NOT NULL REFERENCES issues(number),
    at INTEGER NOT NULL,
    who_kind TEXT NOT NULL CHECK (who_kind IN ('user','session')),
    who TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('create','edit','move')),
    from_state TEXT,
    to_state TEXT,
    result TEXT,
    note TEXT NOT NULL,
    evidence TEXT NOT NULL,
    commit_ref TEXT NOT NULL
);
CREATE INDEX history_number ON history(number, id);
CREATE TABLE links (
    number INTEGER NOT NULL REFERENCES issues(number),
    req_id TEXT NOT NULL CHECK (req_id GLOB 'REQ-[0-9][0-9][0-9]*'),
    PRIMARY KEY (number, req_id)
);
CREATE TRIGGER history_no_update BEFORE UPDATE ON history
BEGIN SELECT RAISE(ABORT, 'history is append-only'); END;
CREATE TRIGGER history_no_delete BEFORE DELETE ON history
BEGIN SELECT RAISE(ABORT, 'history is append-only'); END;
CREATE VIRTUAL TABLE issues_fts USING fts5(
    title, criteria, next_step, blocker, reqs, notes,
    tokenize = 'porter unicode61 remove_diacritics 2'
);
CREATE TRIGGER issues_fts_insert AFTER INSERT ON issues BEGIN
    INSERT INTO issues_fts(rowid, title, criteria, next_step, blocker, reqs, notes)
    VALUES (new.number, new.title, new.criteria, new.next_step, new.blocker, '', '');
END;
CREATE TRIGGER issues_fts_update AFTER UPDATE ON issues BEGIN
    UPDATE issues_fts SET title = new.title, criteria = new.criteria,
        next_step = new.next_step, blocker = new.blocker
    WHERE rowid = new.number;
END;
CREATE TRIGGER links_fts_insert AFTER INSERT ON links BEGIN
    UPDATE issues_fts SET reqs = (SELECT group_concat(req_id, ' ') FROM links WHERE number = new.number)
    WHERE rowid = new.number;
END;
CREATE TRIGGER links_fts_delete AFTER DELETE ON links BEGIN
    UPDATE issues_fts SET reqs = coalesce((SELECT group_concat(req_id, ' ') FROM links WHERE number = old.number), '')
    WHERE rowid = old.number;
END;
CREATE TRIGGER history_fts_insert AFTER INSERT ON history BEGIN
    UPDATE issues_fts SET notes = notes || ' ' || new.note || ' ' || new.evidence
    WHERE rowid = new.number;
END;
"#;

/// Schema v2 (REQ-048): states are a workflow's ids, history records
/// workflow moves, and the workflow and its history are kept. SQLite cannot
/// drop a CHECK, so `issues` and `history` are rebuilt (SQLite's ALTER
/// TABLE procedure; `open_db` runs it with foreign keys off and checks them
/// before COMMIT). The append-only triggers are dropped only here and
/// recreated before the step ends; the search index is kept as it is.
pub const SCHEMA_V2: &str = r#"
DROP TRIGGER history_no_update;
DROP TRIGGER history_no_delete;
CREATE TABLE issues_v2 (
    number INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    criteria TEXT NOT NULL,
    state TEXT NOT NULL CHECK (length(state) BETWEEN 1 AND 32),
    owner TEXT,
    reviewer TEXT,
    qa_owner TEXT,
    next_step TEXT NOT NULL,
    blocker TEXT NOT NULL,
    waits_for INTEGER REFERENCES issues(number),
    priority INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
INSERT INTO issues_v2 (number, title, criteria, state, owner, reviewer, qa_owner, next_step,
    blocker, waits_for, priority, created_at, updated_at)
SELECT number, title, criteria, state, owner, reviewer, qa_owner, next_step,
    blocker, waits_for, priority, created_at, updated_at FROM issues;
DROP TABLE issues;
ALTER TABLE issues_v2 RENAME TO issues;
CREATE TABLE history_v2 (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    number INTEGER NOT NULL REFERENCES issues(number),
    at INTEGER NOT NULL,
    who_kind TEXT NOT NULL CHECK (who_kind IN ('user','session')),
    who TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('create','edit','move','workflow')),
    from_state TEXT,
    to_state TEXT,
    result TEXT,
    note TEXT NOT NULL,
    evidence TEXT NOT NULL,
    commit_ref TEXT NOT NULL
);
INSERT INTO history_v2 (id, number, at, who_kind, who, kind, from_state, to_state, result,
    note, evidence, commit_ref)
SELECT id, number, at, who_kind, who, kind, from_state, to_state, result,
    note, evidence, commit_ref FROM history;
DROP TABLE history;
ALTER TABLE history_v2 RENAME TO history;
CREATE INDEX history_number ON history(number, id);
CREATE TRIGGER history_no_update BEFORE UPDATE ON history
BEGIN SELECT RAISE(ABORT, 'history is append-only'); END;
CREATE TRIGGER history_no_delete BEFORE DELETE ON history
BEGIN SELECT RAISE(ABORT, 'history is append-only'); END;
CREATE TRIGGER issues_fts_insert AFTER INSERT ON issues BEGIN
    INSERT INTO issues_fts(rowid, title, criteria, next_step, blocker, reqs, notes)
    VALUES (new.number, new.title, new.criteria, new.next_step, new.blocker, '', '');
END;
CREATE TRIGGER issues_fts_update AFTER UPDATE ON issues BEGIN
    UPDATE issues_fts SET title = new.title, criteria = new.criteria,
        next_step = new.next_step, blocker = new.blocker
    WHERE rowid = new.number;
END;
CREATE TRIGGER history_fts_insert AFTER INSERT ON history BEGIN
    UPDATE issues_fts SET notes = notes || ' ' || new.note || ' ' || new.evidence
    WHERE rowid = new.number;
END;
CREATE TABLE workflow (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    json TEXT NOT NULL,
    version INTEGER NOT NULL CHECK (version >= 1)
);
CREATE TABLE workflow_history (
    version INTEGER PRIMARY KEY CHECK (version >= 1),
    at INTEGER NOT NULL,
    who TEXT NOT NULL,
    json TEXT NOT NULL
);
CREATE TRIGGER workflow_history_no_update BEFORE UPDATE ON workflow_history
BEGIN SELECT RAISE(ABORT, 'workflow history is append-only'); END;
CREATE TRIGGER workflow_history_no_delete BEFORE DELETE ON workflow_history
BEGIN SELECT RAISE(ABORT, 'workflow history is append-only'); END;
"#;

/// Schema v3 (REQ-052): release cards and the link to them. Columns are
/// added, so every existing row becomes an `issue` with no version and no
/// link (AC-11); a version is unique among release cards, closed ones too.
pub const SCHEMA_V3: &str = r#"
ALTER TABLE issues ADD COLUMN kind TEXT NOT NULL DEFAULT 'issue' CHECK (kind IN ('issue','release'));
ALTER TABLE issues ADD COLUMN version TEXT;
ALTER TABLE issues ADD COLUMN release TEXT;
CREATE UNIQUE INDEX issues_release_version ON issues(version) WHERE kind = 'release';
CREATE INDEX issues_release_link ON issues(release);
"#;

/// The project goal (REQ-043 A-2 W-10, D-B9): a project setting beside
/// the workflow, set and cleared by the user only. Step 4, after
/// REQ-052's v3.
pub const SCHEMA_V4: &str = r#"
CREATE TABLE project_goal (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    goal TEXT NOT NULL CHECK (length(goal) BETWEEN 1 AND 200),
    at INTEGER NOT NULL
);
"#;

/// Why a call on the store is refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Issue(#[from] IssueError),
    /// A page move carried a version that is no longer current (AC-24).
    #[error("Issue #{number} changed since it was read (version {current})")]
    Conflict { number: u32, current: usize },
    /// A workflow save carried a version that is no longer current.
    #[error("The workflow changed since it was read (version {current})")]
    WorkflowConflict { current: u64 },
    /// A workflow save was refused: every problem found.
    #[error("{}", .0.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("; "))]
    Workflow(Vec<Problem>),
    #[error("{0}")]
    Delivery(String),
}

/// One search match: the issue, its snippet and its blocker mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub issue: Issue,
    pub snippet: String,
    pub blocked: bool,
}

/// The workflow a project's issues follow, with the version a save must
/// carry (0 while the default applies).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedWorkflow {
    pub workflow: Workflow,
    pub version: u64,
    /// No workflow was saved: REQ-043's default applies.
    pub default: bool,
}

struct EditEnvironment<'a> {
    live: &'a dyn Fn(&str) -> bool,
    roster: &'a Roster,
    delivery: Option<&'a dyn Fn(&Issue) -> crate::delivery::Context>,
}

/// Trusted inputs for an atomic admin move and its post-transition handoff.
pub struct UserMoveContext<'a> {
    pub assign: &'a fields::Assignees,
    pub roster: &'a Roster,
    pub delivery: Option<&'a dyn Fn(&Issue) -> crate::delivery::Context>,
}

pub struct IssueStore {
    db: Connection,
    /// Test hook: fail a change after its writes, before COMMIT (AC-9).
    #[cfg(test)]
    pub(crate) fail_before_commit: bool,
}

fn sql(e: rusqlite::Error) -> Refusal {
    Refusal::Store(project_store::sql_error(FILE, &e))
}
fn unreadable(reason: &str) -> Refusal {
    Refusal::Store(StoreError::Unreadable {
        file: FILE.into(),
        reason: reason.into(),
    })
}
fn who_parts(who: &Who) -> (&'static str, &str) {
    match who {
        Who::User => ("user", "user"),
        Who::Session(name) => ("session", name.as_str()),
    }
}
fn bad_row(reason: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        reason.to_owned().into(),
    )
}

/// Unix seconds as SQLite stores them (a signed 64-bit integer).
fn time(stored: i64) -> Result<u64, rusqlite::Error> {
    u64::try_from(stored).map_err(|_| bad_row("time"))
}
fn stored_time(at: u64) -> Result<i64, rusqlite::Error> {
    i64::try_from(at).map_err(|_| bad_row("time"))
}

impl IssueStore {
    /// Opens (or creates) the project's `issues.db` in its id folder.
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        let mut store = Self {
            db: project_store::open_db_with(
                &dir.join(FILE),
                &[
                    SCHEMA_V1,
                    SCHEMA_V2,
                    SCHEMA_V3,
                    SCHEMA_V4,
                    delivery_store::SCHEMA_V5,
                    assignment_store::SCHEMA_V6,
                    assignment_store::SCHEMA_V7,
                ],
                |db, from| assignment_store::backup(db, from, dir),
                assignment_store::migrate,
            )?,
            #[cfg(test)]
            fail_before_commit: false,
        };
        store
            .initialize_delivery()
            .map_err(|e| StoreError::Unreadable {
                file: FILE.into(),
                reason: e.to_string(),
            })?;
        Ok(store)
    }

    fn read_issue(db: &Connection, number: u32) -> Result<Option<Issue>, rusqlite::Error> {
        let row = db
            .query_row(
                "SELECT number, title, criteria, state, owner, reviewer, qa_owner, next_step, blocker, \
                 waits_for, priority, created_at, updated_at, kind, version, release, assigned, assignment_history, authorship FROM issues \
                 WHERE number = ?1",
                [number],
                |r| {
                    let criteria: String = r.get(2)?;
                    let state: String = r.get(3)?;
                    let kind: String = r.get(13)?;
                    let version = |i: usize| -> Result<Option<Version>, rusqlite::Error> {
                        let text: Option<String> = r.get(i)?;
                        text.map(|t| Version::parse(&t).map_err(|_| bad_row("version")))
                            .transpose()
                    };
                    Ok(Issue {
                        number: r.get(0)?,
                        title: r.get(1)?,
                        criteria: serde_json::from_str(&criteria).map_err(|_| bad_row("criteria"))?,
                        state: StateId::parse(&state).ok_or_else(|| bad_row("state"))?,
                        owner: r.get(4)?,
                        reviewer: r.get(5)?,
                        qa_owner: r.get(6)?,
                        next_step: r.get(7)?,
                        blocker: r.get(8)?,
                        waits_for: r.get(9)?,
                        requirements: Vec::new(),
                        priority: r.get(10)?,
                        created_at: time(r.get(11)?)?,
                        updated_at: time(r.get(12)?)?,
                        history: Vec::new(),
                        kind: Kind::parse(&kind).map_err(|_| bad_row("kind"))?,
                        version: version(14)?,
                        release: version(15)?,
                        assigned: r.get(16)?,
                        assignment_history: serde_json::from_str(&r.get::<_, String>(17)?).map_err(|_| bad_row("assignment history"))?,
                        authorship: serde_json::from_str(&r.get::<_, String>(18)?).map_err(|_| bad_row("authorship"))?,
                    })
                },
            )
            .optional()?;
        let Some(mut issue) = row else {
            return Ok(None);
        };
        let mut links =
            db.prepare_cached("SELECT req_id FROM links WHERE number = ?1 ORDER BY rowid")?;
        issue.requirements = links
            .query_map([number], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut history = db.prepare_cached(
            "SELECT at, who_kind, who, kind, from_state, to_state, result, note, evidence, commit_ref \
             FROM history WHERE number = ?1 ORDER BY id",
        )?;
        issue.history = history
            .query_map([number], |r| {
                let who_kind: String = r.get(1)?;
                let kind: String = r.get(3)?;
                let state = |i: usize| -> Result<Option<StateId>, rusqlite::Error> {
                    let text: Option<String> = r.get(i)?;
                    text.map(|t| StateId::parse(&t).ok_or_else(|| bad_row("state")))
                        .transpose()
                };
                let result: Option<String> = r.get(6)?;
                Ok(Change {
                    at: time(r.get(0)?)?,
                    who: if who_kind == "user" {
                        Who::User
                    } else {
                        Who::Session(r.get(2)?)
                    },
                    kind: match kind.as_str() {
                        "create" => ChangeKind::Create,
                        "edit" => ChangeKind::Edit,
                        "workflow" => ChangeKind::Workflow,
                        _ => ChangeKind::Move,
                    },
                    from: state(4)?,
                    to: state(5)?,
                    result: result
                        .map(|t| Verdict::parse(&t).ok_or_else(|| bad_row("result")))
                        .transpose()?,
                    note: r.get(7)?,
                    evidence: r.get(8)?,
                    commit: r.get(9)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(Some(issue))
    }

    /// Writes `next` (its row, its links when they changed, and its newest
    /// history entry) inside the open transaction.
    fn write(db: &Connection, next: &Issue, before: Option<&Issue>) -> Result<(), rusqlite::Error> {
        Self::write_legacy_row(db, next, before)?;
        if before.is_some_and(|old| !next.assignment_history.starts_with(&old.assignment_history)) {
            return Err(bad_row("assignment history is append-only"));
        }
        if before.is_some_and(|old| !next.authorship.starts_with(&old.authorship)) {
            return Err(bad_row("authorship is append-only"));
        }
        let authorship =
            serde_json::to_string(&next.authorship).map_err(|_| bad_row("authorship"))?;
        let assignment_history = serde_json::to_string(&next.assignment_history)
            .map_err(|_| bad_row("assignment history"))?;
        db.execute(
            "UPDATE issues SET assigned=?2, assignment_history=?3, authorship=?4 WHERE number=?1",
            params![next.number, next.assigned, assignment_history, authorship],
        )?;
        Ok(())
    }

    /// Historical-schema fixture seeding; never a runtime compatibility path.
    #[cfg(test)]
    pub(super) fn write_legacy(
        db: &Connection,
        next: &Issue,
        before: Option<&Issue>,
    ) -> Result<(), rusqlite::Error> {
        let mut historical = next.clone();
        if historical.owner.is_none() {
            historical.owner = historical.assigned.clone();
        }
        Self::write_legacy_row(db, &historical, before)
    }

    fn write_legacy_row(
        db: &Connection,
        next: &Issue,
        before: Option<&Issue>,
    ) -> Result<(), rusqlite::Error> {
        let criteria = serde_json::to_string(&next.criteria).map_err(|_| bad_row("criteria"))?;
        let values = params![
            next.number,
            next.title,
            criteria,
            next.state.as_str(),
            before.map_or(&next.owner, |old| &old.owner),
            before.map_or(&next.reviewer, |old| &old.reviewer),
            before.map_or(&next.qa_owner, |old| &old.qa_owner),
            next.next_step,
            next.blocker,
            next.waits_for,
            next.priority,
            stored_time(next.created_at)?,
            stored_time(next.updated_at)?,
        ];
        if before.is_none() {
            db.execute(
                "INSERT INTO issues (number, title, criteria, state, owner, reviewer, qa_owner, next_step, \
                 blocker, waits_for, priority, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                values,
            )?;
        } else {
            db.execute(
                "UPDATE issues SET title = ?2, criteria = ?3, state = ?4, owner = ?5, reviewer = ?6, \
                 qa_owner = ?7, next_step = ?8, blocker = ?9, waits_for = ?10, priority = ?11, \
                 created_at = ?12, updated_at = ?13 WHERE number = ?1",
                values,
            )?;
        }
        // The release columns (REQ-052), only when they are not the
        // defaults every row has, or changed: a plain issue is written as
        // before v3.
        let release_parts = |i: &Issue| (i.kind, i.version.clone(), i.release.clone());
        let plain = (Kind::Issue, None, None);
        if release_parts(next) != before.map_or(plain, release_parts) {
            db.execute(
                "UPDATE issues SET kind = ?2, version = ?3, release = ?4 WHERE number = ?1",
                params![
                    next.number,
                    next.kind.as_str(),
                    next.version.as_ref().map(Version::as_str),
                    next.release.as_ref().map(Version::as_str),
                ],
            )?;
        }
        if before.is_none_or(|b| b.requirements != next.requirements) {
            db.execute("DELETE FROM links WHERE number = ?1", [next.number])?;
            for id in &next.requirements {
                db.execute(
                    "INSERT INTO links (number, req_id) VALUES (?1, ?2)",
                    params![next.number, id],
                )?;
            }
        }
        // The entries the change appended: one, or an edit and a move for a
        // page move that assigns (REQ-048 A-1).
        let kept = before.map_or(0, |b| b.history.len());
        let added = next.history.get(kept..).unwrap_or_default();
        if added.is_empty() {
            return Err(bad_row("history"));
        }
        for entry in added {
            let (who_kind, who) = who_parts(&entry.who);
            db.execute(
                "INSERT INTO history (number, at, who_kind, who, kind, from_state, to_state, result, note, \
                 evidence, commit_ref) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    next.number,
                    stored_time(entry.at)?,
                    who_kind,
                    who,
                    entry.kind.as_str(),
                    entry.from.as_ref().map(StateId::as_str),
                    entry.to.as_ref().map(StateId::as_str),
                    entry.result.map(Verdict::as_str),
                    entry.note,
                    entry.evidence,
                    entry.commit,
                ],
            )?;
        }
        Ok(())
    }

    /// Runs one change in a `BEGIN IMMEDIATE` transaction: `change` gets
    /// the current issue (or `None` for a create) and gives the next one.
    fn change(
        &mut self,
        number: Option<u32>,
        change: impl FnOnce(&Connection, Option<&Issue>) -> Result<Issue, Refusal>,
    ) -> Result<Issue, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let before = match number {
            Some(n) => Some(
                Self::read_issue(&tx, n)
                    .map_err(sql)?
                    .ok_or(IssueError::NotFound(n))?,
            ),
            None => None,
        };
        let next = change(&tx, before.as_ref())?;
        Self::write(&tx, &next, before.as_ref()).map_err(sql)?;
        Self::sync_delivery(&tx, &next, before.as_ref())?;
        #[cfg(test)]
        if self.fail_before_commit {
            return Err(Refusal::Store(StoreError::Unreadable {
                file: FILE.into(),
                reason: "fault injected before commit".into(),
            }));
        }
        tx.commit().map_err(sql)?;
        Ok(next)
    }

    fn read_workflow(db: &Connection) -> Result<SavedWorkflow, Refusal> {
        let row: Option<(String, i64)> = db
            .query_row("SELECT json, version FROM workflow WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()
            .map_err(sql)?;
        Ok(match row {
            None => SavedWorkflow {
                workflow: default_workflow(),
                version: 0,
                default: true,
            },
            Some((json, version)) => SavedWorkflow {
                workflow: serde_json::from_str(&json)
                    .map_err(|e| unreadable(&format!("workflow: {e}")))?,
                version: u64::try_from(version).map_err(|_| unreadable("workflow version"))?,
                default: false,
            },
        })
    }

    /// The issues in each state.
    fn counts(db: &Connection) -> Result<BTreeMap<StateId, usize>, Refusal> {
        let mut query = db
            .prepare_cached(
                "SELECT state, count(*) FROM issues WHERE kind = 'issue' GROUP BY state",
            )
            .map_err(sql)?;
        let rows: Vec<(String, i64)> = query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql)?
            .collect::<Result<_, _>>()
            .map_err(sql)?;
        rows.into_iter()
            .map(|(state, n)| {
                let id = StateId::parse(&state).ok_or_else(|| unreadable("state"))?;
                Ok((id, usize::try_from(n).unwrap_or(0)))
            })
            .collect()
    }

    /// The project's workflow and its version (REQ-048).
    pub fn saved_workflow(&self) -> Result<SavedWorkflow, Refusal> {
        Self::read_workflow(&self.db)
    }
    pub fn workflow(&self) -> Result<Workflow, Refusal> {
        Ok(self.saved_workflow()?.workflow)
    }
    pub fn state_counts(&self) -> Result<BTreeMap<StateId, usize>, Refusal> {
        Self::counts(&self.db)
    }

    /// The project goal, when the user set one (REQ-043 A-2 W-10).
    pub fn goal(&self) -> Result<Option<String>, Refusal> {
        self.db
            .query_row("SELECT goal FROM project_goal WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(sql)
    }

    /// Sets (checked, stored trimmed) or clears the project goal, as the
    /// user's change (AC-50, AC-52); the stored goal.
    pub fn set_goal(&mut self, goal: Option<&str>, at: u64) -> Result<Option<String>, Refusal> {
        let goal = goal.map(fields::check_goal).transpose()?;
        match &goal {
            Some(text) => self.db.execute(
                "INSERT INTO project_goal (id, goal, at) VALUES (1, ?1, ?2) \
                 ON CONFLICT (id) DO UPDATE SET goal = excluded.goal, at = excluded.at",
                params![text, stored_time(at).map_err(sql)?],
            ),
            None => self.db.execute("DELETE FROM project_goal WHERE id = 1", []),
        }
        .map_err(sql)?;
        Ok(goal)
    }

    /// What saving `next` would do, without saving (`workflow_check`).
    pub fn check_workflow(
        &self,
        next: &Workflow,
        moves: &BTreeMap<StateId, StateId>,
        known_role: &dyn Fn(&str) -> bool,
    ) -> Result<Result<Plan, Checked>, Refusal> {
        Ok(workflow::plan_change(
            next,
            &Self::counts(&self.db)?,
            moves,
            known_role,
        ))
    }

    /// Saves `next` by the user in one `BEGIN IMMEDIATE` transaction
    /// (REQ-048 AC-6, AC-7): `version` must be the stored one; the workflow
    /// must be valid; the issues of each removed state move to the state
    /// `moves` names, each with one `workflow` history entry; then the
    /// workflow and its history row are written.
    pub fn save_workflow(
        &mut self,
        version: u64,
        next: Workflow,
        moves: &BTreeMap<StateId, StateId>,
        at: u64,
        known_role: &dyn Fn(&str) -> bool,
    ) -> Result<SavedWorkflow, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let current = Self::read_workflow(&tx)?;
        if current.version != version {
            return Err(Refusal::WorkflowConflict {
                current: current.version,
            });
        }
        let plan = workflow::plan_change(&next, &Self::counts(&tx)?, moves, known_role)
            .map_err(|checked| Refusal::Workflow(checked.errors))?;
        let numbers: Vec<u32> = {
            let mut query = tx
                .prepare_cached("SELECT number FROM issues WHERE kind = 'issue' ORDER BY number")
                .map_err(sql)?;
            query
                .query_map([], |r| r.get(0))
                .map_err(sql)?
                .collect::<Result<_, _>>()
                .map_err(sql)?
        };
        for number in numbers {
            let before = Self::read_issue(&tx, number)
                .map_err(sql)?
                .ok_or(IssueError::NotFound(number))?;
            let playbook = Self::read_playbook(&tx, number)?;
            if !playbook.configuration.delivery.is_empty() {
                if plan.target(&before.state).is_some() {
                    return Err(Refusal::Delivery(format!(
                        "Issue #{number} has a pinned delivery plan; explicitly adopt a compatible workflow before removing its stage"
                    )));
                }
                continue;
            }
            // Empty plans preserve the pre-delivery workflow-save contract.
            let adopted = crate::delivery::adopt(
                &playbook,
                next.clone(),
                version + 1,
                playbook.version,
                &crate::delivery::Actor::Admin,
                "Project workflow saved for legacy empty plan",
                stored_time(at).map_err(sql)?,
            )
            .map_err(|e| Refusal::Delivery(e.to_string()))?;
            Self::write_playbook(&tx, number, &adopted, Some(&playbook))?;
            let mut next_issue = if let Some(to) = plan.target(&before.state) {
                super::move_by_workflow(&before, to.clone(), at)
            } else {
                before.clone()
            };
            if !before.authorship.is_empty() && next.is_open(&next_issue.state) {
                if next_issue.history.len() == before.history.len() {
                    next_issue.history.push(Change {
                        at,
                        who: Who::User,
                        kind: ChangeKind::Edit,
                        from: None,
                        to: None,
                        result: None,
                        note: "Workflow changed; current authorship needs new evidence".into(),
                        evidence: String::new(),
                        commit: String::new(),
                    });
                    next_issue.updated_at = at;
                }
                next_issue.invalidate_authorship();
            }
            if next_issue.history.len() > before.history.len() {
                Self::write(&tx, &next_issue, Some(&before)).map_err(sql)?;
            }
        }
        let json = serde_json::to_string(&next).map_err(|_| unreadable("workflow"))?;
        let saved = version + 1;
        let stored = i64::try_from(saved).map_err(|_| unreadable("workflow version"))?;
        tx.execute(
            "INSERT INTO workflow_history (version, at, who, json) VALUES (?1, ?2, 'user', ?3)",
            params![stored, stored_time(at).map_err(sql)?, json],
        )
        .map_err(sql)?;
        tx.execute(
            "INSERT INTO workflow (id, json, version) VALUES (1, ?1, ?2) \
             ON CONFLICT (id) DO UPDATE SET json = excluded.json, version = excluded.version",
            params![json, stored],
        )
        .map_err(sql)?;
        #[cfg(test)]
        if self.fail_before_commit {
            return Err(unreadable("fault injected before commit"));
        }
        tx.commit().map_err(sql)?;
        Ok(SavedWorkflow {
            workflow: next,
            version: saved,
            default: false,
        })
    }

    /// Every issue as `db` reads it, by number.
    fn all_in(db: &Connection) -> Result<Vec<Issue>, Refusal> {
        let numbers: Vec<u32> = {
            let mut query = db
                .prepare_cached("SELECT number FROM issues ORDER BY number")
                .map_err(sql)?;
            query
                .query_map([], |r| r.get(0))
                .map_err(sql)?
                .collect::<Result<_, _>>()
                .map_err(sql)?
        };
        numbers
            .into_iter()
            .map(|n| {
                Self::read_issue(db, n)
                    .map_err(sql)?
                    .ok_or(Refusal::Issue(IssueError::NotFound(n)))
            })
            .collect()
    }

    /// The WIP limit's check of a change from `before` to `next` against
    /// the issues as read in the change's transaction (REQ-043 A-2 W-8).
    fn wip_ok(
        db: &Connection,
        workflow: &Workflow,
        before: &Issue,
        next: &Issue,
        roster: &Roster,
    ) -> Result<(), Refusal> {
        let issues = Self::all_in(db)?;
        let snapshots: BTreeMap<u32, Workflow> = issues
            .iter()
            .map(|i| Self::workflow_for(db, i).map(|w| (i.number, w)))
            .collect::<Result<_, _>>()?;
        Ok(working::check_wip_with(
            workflow,
            &issues,
            before,
            next,
            roster,
            &|i| &snapshots[&i.number],
        )?)
    }

    fn exists(db: &Connection, number: u32) -> bool {
        db.query_row("SELECT 1 FROM issues WHERE number = ?1", [number], |_| {
            Ok(())
        })
        .optional()
        .is_ok_and(|found| found.is_some())
    }

    /// [`Self::create_in`] with sessions told live by `live` and no roles,
    /// for the tests of plain issues (REQ-043, REQ-048).
    #[cfg(test)]
    pub fn create(
        &mut self,
        new: NewIssue,
        who: Who,
        at: u64,
        live: &dyn Fn(&str) -> bool,
    ) -> Result<Issue, Refusal> {
        self.create_with(new, who, at, live, &Roster::default())
    }

    /// Creates the next issue, numbered max + 1 inside the transaction: an
    /// issue in the workflow's start state, or a release card in `planning`
    /// by a release manager with an unused version (REQ-052); a link names a
    /// planning release.
    pub fn create_in(
        &mut self,
        new: NewIssue,
        who: Who,
        at: u64,
        roster: &Roster,
    ) -> Result<Issue, Refusal> {
        self.create_with(new, who, at, &|n| roster.is_live(n), roster)
    }

    fn create_with(
        &mut self,
        new: NewIssue,
        who: Who,
        at: u64,
        live: &dyn Fn(&str) -> bool,
        roster: &Roster,
    ) -> Result<Issue, Refusal> {
        self.change(None, |db, _| {
            let workflow = Self::read_workflow(db)?.workflow;
            let mover = roster.mover(&who);
            if new.priority.is_some() {
                assignment_store::check_priority(&mover)?;
            }
            let used = match &new.version {
                Some(v) => Self::card(db, v)?.is_some(),
                None => false,
            };
            release::check_new(new.kind, new.version.as_ref(), used, &mover)?;
            let to = new
                .release
                .as_ref()
                .map(|v| Self::named_card(db, v))
                .transpose()?;
            let planning = ReleaseState::Planning.id();
            let start = match new.kind {
                Kind::Release => &planning,
                Kind::Issue => workflow
                    .start()
                    .ok_or_else(|| unreadable("the workflow has no start state"))?,
            };
            let number: u32 = db
                .query_row("SELECT coalesce(max(number), 0) + 1 FROM issues", [], |r| {
                    r.get(0)
                })
                .map_err(sql)?;
            let exists = |n: u32| Self::exists(db, n);
            let context = Context {
                exists: &exists,
                live,
            };
            let note = new.note.clone();
            let mut issue = fields::create(number, new, start, who.clone(), at, &context)?;
            issue.record_assignment(roster, who, at);
            assignment_store::check_assignment(&issue, None, &mover)?;
            if issue.kind == Kind::Issue && issue.assigned.is_some() {
                for rule in workflow.rules(start) {
                    super::check_rule(start, rule, issue.assignee(rule.field), roster)?;
                }
            }
            if to.is_some() {
                release::check_link(&workflow, &issue, None, to.as_ref(), &mover, &note)?;
            }
            if issue.kind == Kind::Issue && issue.assigned.is_some() {
                let mut unassigned = issue.clone();
                unassigned.assigned = None;
                Self::wip_ok(db, &workflow, &unassigned, &issue, roster)?;
            }
            Ok(issue)
        })
    }

    /// Edits an issue: a session field names a session of `roster`, and
    /// the fields its state rules keep meeting their rules (REQ-048 A-1).
    pub fn edit_in(
        &mut self,
        number: u32,
        edit: Edit,
        who: Who,
        at: u64,
        roster: &Roster,
    ) -> Result<Issue, Refusal> {
        self.edit_with(number, edit, who, at, &|n| roster.is_live(n), roster)
    }

    /// [`Self::edit_in`] with sessions told live by `live` and no roles, for
    /// the tests of workflows without assignment rules (REQ-043, REQ-048).
    #[cfg(test)]
    pub fn edit(
        &mut self,
        number: u32,
        edit: Edit,
        who: Who,
        at: u64,
        live: &dyn Fn(&str) -> bool,
    ) -> Result<Issue, Refusal> {
        self.edit_with(number, edit, who, at, live, &Roster::default())
    }

    fn edit_with(
        &mut self,
        number: u32,
        edit: Edit,
        who: Who,
        at: u64,
        live: &dyn Fn(&str) -> bool,
        roster: &Roster,
    ) -> Result<Issue, Refusal> {
        self.edit_in_context(
            number,
            edit,
            who,
            at,
            EditEnvironment {
                live,
                roster,
                delivery: None,
            },
        )
    }

    /// Assignment edits and newly resolvable exact-target intents commit together.
    pub fn edit_in_with_delivery(
        &mut self,
        number: u32,
        edit: Edit,
        who: Who,
        at: u64,
        roster: &Roster,
        context_for: &dyn Fn(&Issue) -> crate::delivery::Context,
    ) -> Result<Issue, Refusal> {
        self.edit_in_context(
            number,
            edit,
            who,
            at,
            EditEnvironment {
                live: &|name| roster.is_live(name),
                roster,
                delivery: Some(context_for),
            },
        )
    }

    fn edit_in_context(
        &mut self,
        number: u32,
        edit: Edit,
        who: Who,
        at: u64,
        environment: EditEnvironment<'_>,
    ) -> Result<Issue, Refusal> {
        let EditEnvironment {
            live,
            roster,
            delivery,
        } = environment;
        self.change_many_with(
            number,
            |db, before| {
                let workflow = Self::workflow_for(db, before)?;
                let exists = |n: u32| Self::exists(db, n);
                let context = Context {
                    exists: &exists,
                    live,
                };
                let mover = roster.mover(&who);
                let link = match &edit.release {
                    None => None,
                    Some(to) => Some((
                        before
                            .release
                            .as_ref()
                            .map(|v| Self::card(db, v))
                            .transpose()?
                            .flatten(),
                        to.as_ref().map(|v| Self::named_card(db, v)).transpose()?,
                    )),
                };
                let note = edit.note.clone();
                let next = fields::edit_in(before, edit, who, at, &context, &workflow, roster)?;
                assignment_store::check_assignment(&next, Some(before), &mover)?;
                Self::wip_ok(db, &workflow, before, &next, roster)?;
                Self::check_selection(db, before, &next, roster)?;
                let mut others = Vec::new();
                if let Some((from, to)) = link
                    && let Some((card, text)) = release::check_link(
                        &workflow,
                        before,
                        from.as_ref(),
                        to.as_ref(),
                        &mover,
                        &note,
                    )?
                {
                    // The note goes into the frozen card's history too (rule 3).
                    let mut card = Self::read_issue(db, card)
                        .map_err(sql)?
                        .ok_or(IssueError::NotFound(card))?;
                    card.history.push(Change {
                        at,
                        who: mover.who(),
                        kind: ChangeKind::Edit,
                        from: None,
                        to: None,
                        result: None,
                        note: text,
                        evidence: String::new(),
                        commit: String::new(),
                    });
                    card.updated_at = at;
                    others.push(card);
                }
                Ok((next, others))
            },
            |db, next| {
                if next.kind == Kind::Issue
                    && let Some(resolve) = delivery
                {
                    let context = resolve(next);
                    let book = Self::read_playbook(db, number)?;
                    Self::queue_ready(db, number, &book, &context)?;
                }
                Ok(())
            },
        )
    }

    fn check_selection(
        db: &Connection,
        before: &Issue,
        next: &Issue,
        roster: &Roster,
    ) -> Result<(), Refusal> {
        if next.kind != Kind::Release {
            return Ok(());
        }
        let old = Self::all_in(db)?;
        let new: Vec<_> = old
            .iter()
            .map(|issue| {
                if issue.number == before.number {
                    next.clone()
                } else {
                    issue.clone()
                }
            })
            .collect();
        let snapshots: BTreeMap<_, _> = new
            .iter()
            .map(|issue| Self::workflow_for(db, issue).map(|w| (issue.number, w)))
            .collect::<Result<_, _>>()?;
        working::check_release_selection(&old, &new, roster, &|issue| &snapshots[&issue.number])?;
        Ok(())
    }

    /// The release card with `version`, as the rules see it.
    fn card(db: &Connection, version: &Version) -> Result<Option<release::Card>, Refusal> {
        let number: Option<u32> = db
            .query_row(
                "SELECT number FROM issues WHERE kind = 'release' AND version = ?1",
                [version.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(sql)?;
        Ok(number
            .map(|n| Self::read_issue(db, n))
            .transpose()
            .map_err(sql)?
            .flatten()
            .as_ref()
            .and_then(release::Card::of))
    }
    /// [`Self::card`], refused when the project has no release `version`.
    fn named_card(db: &Connection, version: &Version) -> Result<release::Card, Refusal> {
        Self::card(db, version)?.ok_or_else(|| {
            Refusal::Issue(IssueError::Release(format!(
                "No release {version} in this project"
            )))
        })
    }
    /// Every issue of `kind`, by number.
    fn of_kind(db: &Connection, kind: Kind) -> Result<Vec<Issue>, Refusal> {
        let numbers: Vec<u32> = {
            let mut query = db
                .prepare_cached("SELECT number FROM issues WHERE kind = ?1 ORDER BY number")
                .map_err(sql)?;
            query
                .query_map([kind.as_str()], |r| r.get(0))
                .map_err(sql)?
                .collect::<Result<_, _>>()
                .map_err(sql)?
        };
        numbers
            .into_iter()
            .map(|n| {
                Self::read_issue(db, n)
                    .map_err(sql)?
                    .ok_or(Refusal::Issue(IssueError::NotFound(n)))
            })
            .collect()
    }

    /// Runs a change of issue `number` that may change others too (REQ-052:
    /// a release move, a link that leaves a frozen release) in one `BEGIN
    /// IMMEDIATE` transaction: `change` gets the current issue and gives its
    /// next state and the next state of every other issue it changes.
    fn change_many(
        &mut self,
        number: u32,
        change: impl FnOnce(&Connection, &Issue) -> Result<(Issue, Vec<Issue>), Refusal>,
    ) -> Result<Issue, Refusal> {
        self.change_many_with(number, change, |_, _| Ok(()))
    }

    fn change_many_with(
        &mut self,
        number: u32,
        change: impl FnOnce(&Connection, &Issue) -> Result<(Issue, Vec<Issue>), Refusal>,
        after: impl FnOnce(&Connection, &Issue) -> Result<(), Refusal>,
    ) -> Result<Issue, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let before = Self::read_issue(&tx, number)
            .map_err(sql)?
            .ok_or(IssueError::NotFound(number))?;
        let (next, others) = change(&tx, &before)?;
        Self::write(&tx, &next, Some(&before)).map_err(sql)?;
        Self::sync_delivery(&tx, &next, Some(&before))?;
        for other in &others {
            let old = Self::read_issue(&tx, other.number)
                .map_err(sql)?
                .ok_or(IssueError::NotFound(other.number))?;
            Self::write(&tx, other, Some(&old)).map_err(sql)?;
            Self::sync_delivery(&tx, other, Some(&old))?;
        }
        after(&tx, &next)?;
        #[cfg(test)]
        if self.fail_before_commit {
            return Err(Refusal::Store(StoreError::Unreadable {
                file: FILE.into(),
                reason: "fault injected before commit".into(),
            }));
        }
        tx.commit().map_err(sql)?;
        Ok(next)
    }

    /// A move of issue `before` (a workflow move under the barrier, REQ-052
    /// rules 4 to 7) or of a release card (its release move), with what
    /// either changes.
    fn plan_move(
        db: &Connection,
        before: &Issue,
        mover: &Mover,
        change: Move,
        at: u64,
        roster: &Roster,
        assign: &fields::Assignees,
    ) -> Result<(Issue, Vec<Issue>), Refusal> {
        let workflow = Self::workflow_for(db, before)?;
        let moving = super::MoveContext { roster };
        if before.kind == Kind::Release {
            if !assign.is_empty() {
                return Err(IssueError::Release("A release move assigns no one".into()).into());
            }
            let version = before
                .version
                .clone()
                .ok_or(IssueError::NotFound(before.number))?;
            let linked: Vec<Issue> = Self::of_kind(db, Kind::Issue)?
                .into_iter()
                .filter(|i| i.release.as_ref() == Some(&version))
                .collect();
            let other_frozen = Self::of_kind(db, Kind::Release)?
                .iter()
                .filter(|c| c.number != before.number)
                .filter_map(release::Card::of)
                .find(|c| c.state == ReleaseState::Frozen);
            let context = ReleaseContext {
                workflow: &workflow,
                linked: &linked,
                other_frozen,
                moving: &moving,
            };
            let snapshots: BTreeMap<u32, Workflow> = linked
                .iter()
                .map(|i| Self::workflow_for(db, i).map(|w| (i.number, w)))
                .collect::<Result<_, _>>()?;
            if ReleaseState::of(&change.to) == Some(ReleaseState::Released) {
                for issue in &linked {
                    let pinned = &snapshots[&issue.number];
                    if !pinned.is_open(&issue.state) {
                        continue;
                    }
                    let target = pinned.release_state().ok_or_else(|| {
                        Refusal::Delivery(format!("Issue #{} has no release state", issue.number))
                    })?;
                    let book = Self::read_playbook(db, issue.number)?;
                    crate::delivery::check_move(&book, &issue.state, target)
                        .map_err(|e| Refusal::Delivery(format!("Issue #{}: {e}", issue.number)))?;
                }
            }
            let plan =
                release::plan_release_move_with(before, mover, change, at, &context, &|i| {
                    snapshots.get(&i.number).unwrap_or(&workflow)
                })?;
            Self::check_selection(db, before, &plan.card, roster)?;
            return Ok((plan.card, plan.issues));
        }
        let reopening = !workflow.is_open(&before.state) && workflow.is_open(&change.to);
        if workflow.is_open(&change.to) && !reopening {
            let active = release::active_release(&Self::all_in(db)?)?;
            if before.release.as_ref() != Some(&active.version) {
                return Err(IssueError::Release(format!(
                    "Issue #{} is queued outside active release {}",
                    before.number, active.version
                ))
                .into());
            }
        }
        let playbook = Self::read_playbook(db, before.number)?;
        crate::delivery::check_move(&playbook, &before.state, &change.to)
            .map_err(|e| Refusal::Delivery(e.to_string()))?;
        let barrier = Barrier::of(&workflow, before, &Self::of_kind(db, Kind::Release)?);
        release::check_barrier(&barrier, before, &change)?;
        let reopened = release::reopened(&barrier, before, &change);
        let mut next = if assign.is_empty() {
            super::apply_move_in(&workflow, before, mover, change, at, &moving)?
        } else {
            super::assign_and_move(&workflow, before, assign, change, at, &moving)?
        };
        if next.authorship.len() > before.authorship.len()
            && let Some(event) = next.authorship.last_mut()
            && matches!(event.evidence, super::authorship::Evidence::Known { .. })
            && let Some(revision) = &playbook.source_revision
        {
            event.source = Some(super::authorship::Source {
                configuration_version: playbook.configuration_version,
                revision: revision.clone(),
                attempt_version: None,
            });
        }
        // Clearing an incompatible successor is phase completion, not a new assignment.
        if next.assigned.is_some() || !assign.is_empty() || before.state == next.state {
            assignment_store::check_assignment(&next, Some(before), mover)?;
        }
        Self::wip_ok(db, &workflow, before, &next, roster)?;
        // Rule 8 (D-10): the released card records the reopen.
        let mut others = Vec::new();
        if let Some((number, note)) = reopened {
            let mut card = Self::read_issue(db, number)
                .map_err(sql)?
                .ok_or(IssueError::NotFound(number))?;
            card.history.push(Change {
                at,
                who: mover.who(),
                kind: ChangeKind::Edit,
                from: None,
                to: None,
                result: None,
                note,
                evidence: String::new(),
                commit: String::new(),
            });
            card.updated_at = at;
            others.push(card);
        }
        Ok((next, others))
    }

    /// Links (`adding`) or unlinks the requirement `id` on an issue (REQ-044
    /// AC-12): the change is made to the issue's requirements as read inside
    /// the write transaction, so a link made meanwhile is kept. `Ok(None)`:
    /// the issue is already as asked; nothing is written.
    #[allow(clippy::too_many_arguments)]
    pub fn link_requirement(
        &mut self,
        number: u32,
        id: &str,
        adding: bool,
        note: String,
        who: Who,
        at: u64,
        live: &dyn Fn(&str) -> bool,
    ) -> Result<Option<Issue>, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let before = Self::read_issue(&tx, number)
            .map_err(sql)?
            .ok_or(IssueError::NotFound(number))?;
        let mut requirements = before.requirements.clone();
        if adding && !requirements.iter().any(|r| r == id) {
            requirements.push(id.to_owned());
        } else if !adding {
            requirements.retain(|r| r != id);
        }
        if requirements == before.requirements {
            return Ok(None);
        }
        let exists = |n: u32| Self::exists(&tx, n);
        let context = Context {
            exists: &exists,
            live,
        };
        let edit = Edit {
            requirements: Some(requirements),
            note,
            ..Edit::default()
        };
        let next = fields::edit(&before, edit, who, at, &context)?;
        Self::write(&tx, &next, Some(&before)).map_err(sql)?;
        Self::sync_delivery(&tx, &next, Some(&before))?;
        tx.commit().map_err(sql)?;
        Ok(Some(next))
    }

    /// [`Self::move_issue_in`] with no live session, for the tests of
    /// workflows without assignment rules (REQ-043, REQ-048).
    #[cfg(test)]
    pub fn move_issue(
        &mut self,
        number: u32,
        change: Move,
        mover: Mover,
        at: u64,
        version: Option<usize>,
    ) -> Result<Issue, Refusal> {
        self.move_issue_in(number, change, mover, at, version, &Roster::default())
    }

    /// Moves an issue along the workflow; `version` (a page move) must be
    /// the current one; the target state's assignment rules are checked
    /// against `roster` (REQ-048 A-1).
    pub fn move_issue_in(
        &mut self,
        number: u32,
        change: Move,
        mover: Mover,
        at: u64,
        version: Option<usize>,
        roster: &Roster,
    ) -> Result<Issue, Refusal> {
        self.change_many(number, |db, before| {
            if let Some(version) = version
                && version != before.version()
            {
                return Err(Refusal::Conflict {
                    number,
                    current: before.version(),
                });
            }
            let none = fields::Assignees::default();
            Self::plan_move(db, before, &mover, change, at, roster, &none)
        })
    }

    /// The user's move on the admin page (REQ-043 AC-24, REQ-048 A-1):
    /// `version` must be the current one (checked before anything else),
    /// and the assignees in `assign` are set with the move, all in one
    /// transaction: a refusal writes nothing.
    pub fn user_move_in(
        &mut self,
        number: u32,
        change: Move,
        at: u64,
        version: usize,
        assign: &fields::Assignees,
        roster: &Roster,
    ) -> Result<Issue, Refusal> {
        self.user_move_in_context(
            number,
            change,
            at,
            version,
            UserMoveContext {
                assign,
                roster,
                delivery: None,
            },
        )
    }

    pub fn user_move_in_context(
        &mut self,
        number: u32,
        change: Move,
        at: u64,
        version: usize,
        context: UserMoveContext<'_>,
    ) -> Result<Issue, Refusal> {
        self.change_many_with(
            number,
            |db, before| {
                if version != before.version() {
                    return Err(Refusal::Conflict {
                        number,
                        current: before.version(),
                    });
                }
                Self::plan_move(
                    db,
                    before,
                    &Mover::User,
                    change,
                    at,
                    context.roster,
                    context.assign,
                )
            },
            |db, next| {
                if next.kind == Kind::Issue
                    && let Some(resolve) = context.delivery
                {
                    let book = Self::read_playbook(db, next.number)?;
                    Self::queue_ready(db, next.number, &book, &resolve(next))?;
                }
                Ok(())
            },
        )
    }

    pub fn get(&self, number: u32) -> Result<Issue, Refusal> {
        Self::read_issue(&self.db, number)
            .map_err(sql)?
            .ok_or(Refusal::Issue(IssueError::NotFound(number)))
    }

    /// Every issue, by number, with its history.
    pub fn all(&self) -> Result<Vec<Issue>, Refusal> {
        Self::all_in(&self.db)
    }

    /// Per-issue snapshots for board, release and current-work projections.
    pub fn workflow_snapshots(&self) -> Result<BTreeMap<u32, Workflow>, Refusal> {
        self.all()?
            .iter()
            .map(|i| Self::workflow_for(&self.db, i).map(|w| (i.number, w)))
            .collect()
    }

    /// Ranked search (AC-27..AC-32): BM25 best first, ties by number; the
    /// filters apply to the ranked matches; at most `limit`.
    pub fn search(&self, text: &str, filter: &Filter, limit: usize) -> Result<Vec<Found>, Refusal> {
        let ranked = self.ranked(text)?;
        let issues = self.all()?;
        let snapshots = self.workflow_snapshots()?;
        let workflow_for = |i: &Issue| &snapshots[&i.number];
        let mut found = Vec::new();
        for (number, snippet) in ranked {
            let Some(issue) = issues.iter().find(|i| i.number == number) else {
                continue;
            };
            let blocked = board::is_blocked_with(issue, &issues, &workflow_for);
            if filter.admits(workflow_for(issue), issue, blocked) {
                found.push(Found {
                    issue: issue.clone(),
                    snippet,
                    blocked,
                });
            }
            if found.len() == limit {
                break;
            }
        }
        Ok(found)
    }

    /// Every match of a search (AC-27..AC-32), BM25 best first, ties by
    /// number, each with its snippet (matched words in `[` `]`).
    pub fn ranked(&self, text: &str) -> Result<Vec<(u32, String)>, Refusal> {
        let query = board::fts_query(text)?;
        let mut statement = self
            .db
            .prepare_cached(
                "SELECT rowid, snippet(issues_fts, -1, '[', ']', '...', 16) FROM issues_fts \
                 WHERE issues_fts MATCH ?1 ORDER BY bm25(issues_fts, 10, 4, 2, 2, 3, 1), rowid",
            )
            .map_err(sql)?;
        let ranked = statement
            .query_map([&query], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(sql)?
            .collect::<Result<_, _>>()
            .map_err(sql)?;
        Ok(ranked)
    }

    /// The connection, for tests that check what the triggers refuse.
    #[cfg(test)]
    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }
}

#[cfg(test)]
#[path = "assign_store_tests.rs"]
mod assign_tests;
#[cfg(test)]
#[path = "release_store_tests.rs"]
mod release_tests;
#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "workflow_store_tests.rs"]
mod workflow_tests;
#[cfg(test)]
#[path = "working_store_tests.rs"]
mod working_tests;

#[cfg(test)]
#[path = "delivery_store_tests.rs"]
mod delivery_tests;
