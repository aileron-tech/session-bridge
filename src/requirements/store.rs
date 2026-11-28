//! A project's requirements in `requirements.db` (REQ-044, with REQ-043's
//! storage rules): schema v1 and its queries. Every change is one
//! `BEGIN IMMEDIATE` transaction: the requirement row, one appended history
//! row and the search index (kept by triggers) change together or not at
//! all; history rows are append-only. Infrastructure; the checks are the
//! pure domain's.
use super::register::Imported;
use super::{
    Change, Draft, Field, FieldChange, Level, Methods, Patch, ReqError, ReqId, Requirement, Status,
    Who, create, update,
};
use crate::issues::board;
use crate::project_store::{self, StoreError};
use rusqlite::{Connection, params};
use std::path::Path;
use thiserror::Error;

pub const FILE: &str = "requirements.db";

/// Schema v1. The search index's `rid` holds the id's digits (`043`), so a
/// query `REQ-043` finds that requirement first.
pub const SCHEMA_V1: &str = r#"
CREATE TABLE requirements (
    number INTEGER PRIMARY KEY CHECK (number > 0),
    text TEXT NOT NULL,
    level TEXT NOT NULL CHECK (level IN ('high','low')),
    parent INTEGER REFERENCES requirements(number),
    derived INTEGER NOT NULL CHECK (derived IN (0,1)),
    status TEXT NOT NULL CHECK (status IN ('draft','approved','deprecated')),
    methods TEXT NOT NULL
);
CREATE TABLE history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    number INTEGER NOT NULL REFERENCES requirements(number),
    at INTEGER NOT NULL,
    who_kind TEXT NOT NULL CHECK (who_kind IN ('user','session','import')),
    who TEXT NOT NULL,
    fields TEXT NOT NULL,
    note TEXT NOT NULL
);
CREATE INDEX history_number ON history(number, id);
CREATE TRIGGER history_no_update BEFORE UPDATE ON history
BEGIN SELECT RAISE(ABORT, 'history is append-only'); END;
CREATE TRIGGER history_no_delete BEFORE DELETE ON history
BEGIN SELECT RAISE(ABORT, 'history is append-only'); END;
CREATE VIRTUAL TABLE requirements_fts USING fts5(
    rid, text,
    tokenize = 'porter unicode61 remove_diacritics 2'
);
CREATE TRIGGER requirements_fts_insert AFTER INSERT ON requirements BEGIN
    INSERT INTO requirements_fts(rowid, rid, text)
    VALUES (new.number, printf('%03d', new.number), new.text);
END;
CREATE TRIGGER requirements_fts_update AFTER UPDATE OF text ON requirements BEGIN
    UPDATE requirements_fts SET text = new.text WHERE rowid = new.number;
END;
"#;

/// Why a call on the store is refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Refusal {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Requirement(#[from] ReqError),
    #[error("search: {0}")]
    Query(String),
    /// A page edit carried a version that is no longer current (AC-23).
    #[error("{id} changed since it was read (version {current})")]
    Conflict { id: ReqId, current: usize },
    /// An import goes into a project without requirements only (AC-9).
    #[error("this project already has requirements; nothing was imported")]
    NotEmpty,
}
impl From<crate::issues::IssueError> for Refusal {
    fn from(e: crate::issues::IssueError) -> Refusal {
        match e {
            crate::issues::IssueError::Query(rule) => Refusal::Query(rule.to_owned()),
            other => Refusal::Query(other.to_string()),
        }
    }
}

/// Which requirements a list shows (all when empty).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub level: Option<Level>,
    pub status: Option<Status>,
}
impl Filter {
    pub fn admits(&self, req: &Requirement) -> bool {
        self.level.is_none_or(|l| req.level == l) && self.status.is_none_or(|s| req.status == s)
    }
}

/// One search match and its snippet (matches marked `[word]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub requirement: Requirement,
    pub snippet: String,
}

pub struct ReqStore {
    db: Connection,
    /// Test hook: fail a change after its writes, before COMMIT.
    #[cfg(test)]
    pub(crate) fail_before_commit: bool,
}

fn sql(e: rusqlite::Error) -> Refusal {
    Refusal::Store(project_store::sql_error(FILE, &e))
}
fn bad_row(reason: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        reason.to_owned().into(),
    )
}
fn time(stored: i64) -> Result<u64, rusqlite::Error> {
    u64::try_from(stored).map_err(|_| bad_row("time"))
}
fn stored_time(at: u64) -> Result<i64, rusqlite::Error> {
    i64::try_from(at).map_err(|_| bad_row("time"))
}
fn who_parts(who: &Who) -> (&'static str, &str) {
    match who {
        Who::User => ("user", "user"),
        Who::Session(name) => ("session", name.as_str()),
        Who::Import(file) => ("import", file.as_str()),
    }
}
fn json<T: serde::de::DeserializeOwned>(text: &str, what: &str) -> Result<T, rusqlite::Error> {
    serde_json::from_str(text).map_err(|_| bad_row(what))
}

/// A requirement row without its history.
fn row(r: &rusqlite::Row) -> Result<Requirement, rusqlite::Error> {
    let level: String = r.get(2)?;
    let status: String = r.get(5)?;
    let methods: String = r.get(6)?;
    let parent: Option<u32> = r.get(3)?;
    Ok(Requirement {
        id: ReqId(r.get(0)?),
        text: r.get(1)?,
        level: Level::parse(&level).map_err(|_| bad_row("level"))?,
        parent: parent.map(ReqId),
        derived: r.get(4)?,
        status: Status::parse(&status).map_err(|_| bad_row("status"))?,
        methods: json::<Methods>(&methods, "methods")?,
        history: Vec::new(),
    })
}
const COLUMNS: &str = "number, text, level, parent, derived, status, methods";

impl ReqStore {
    /// Opens (or creates) the project's `requirements.db` in its id folder.
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        Ok(Self {
            db: project_store::open_db(&dir.join(FILE), &[SCHEMA_V1])?,
            #[cfg(test)]
            fail_before_commit: false,
        })
    }

    /// Every requirement by id, with its history oldest first.
    fn read_all(db: &Connection) -> Result<Vec<Requirement>, rusqlite::Error> {
        let mut reqs: Vec<Requirement> = db
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM requirements ORDER BY number"
            ))?
            .query_map([], row)?
            .collect::<Result<_, _>>()?;
        let mut history = db.prepare_cached(
            "SELECT number, at, who_kind, who, fields, note FROM history ORDER BY number, id",
        )?;
        let entries = history.query_map([], |r| {
            let who_kind: String = r.get(2)?;
            let who: String = r.get(3)?;
            let fields: String = r.get(4)?;
            Ok((
                r.get::<_, u32>(0)?,
                Change {
                    who: match who_kind.as_str() {
                        "user" => Who::User,
                        "import" => Who::Import(who),
                        _ => Who::Session(who),
                    },
                    at: time(r.get(1)?)?,
                    fields: json::<Vec<FieldChange>>(&fields, "fields")?,
                    note: r.get(5)?,
                },
            ))
        })?;
        for entry in entries {
            let (number, change) = entry?;
            if let Some(req) = reqs.iter_mut().find(|r| r.id.0 == number) {
                req.history.push(change);
            }
        }
        Ok(reqs)
    }

    /// Writes `next` (its row and its newest history entry) inside the
    /// open transaction.
    fn write(db: &Connection, next: &Requirement, insert: bool) -> Result<(), rusqlite::Error> {
        let methods = serde_json::to_string(&next.methods).map_err(|_| bad_row("methods"))?;
        let values = params![
            next.id.0,
            next.text,
            next.level.as_str(),
            next.parent.map(|p| p.0),
            next.derived,
            next.status.as_str(),
            methods,
        ];
        if insert {
            db.execute(
                &format!(
                    "INSERT INTO requirements ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
                ),
                values,
            )?;
        } else {
            db.execute(
                "UPDATE requirements SET text = ?2, level = ?3, parent = ?4, derived = ?5, \
                 status = ?6, methods = ?7 WHERE number = ?1",
                values,
            )?;
        }
        let entry = next.history.last().ok_or_else(|| bad_row("history"))?;
        let (who_kind, who) = who_parts(&entry.who);
        let fields = serde_json::to_string(&entry.fields).map_err(|_| bad_row("fields"))?;
        db.execute(
            "INSERT INTO history (number, at, who_kind, who, fields, note) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                next.id.0,
                stored_time(entry.at)?,
                who_kind,
                who,
                fields,
                entry.note
            ],
        )?;
        Ok(())
    }

    /// Runs one change in a `BEGIN IMMEDIATE` transaction: `change` gets
    /// every requirement as it is and gives the requirements to write
    /// (`true`: a new one).
    fn change<T>(
        &mut self,
        change: impl FnOnce(&[Requirement]) -> Result<(Vec<(Requirement, bool)>, T), Refusal>,
    ) -> Result<T, Refusal> {
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sql)?;
        let existing = Self::read_all(&tx).map_err(sql)?;
        let (writes, out) = change(&existing)?;
        for (req, insert) in &writes {
            Self::write(&tx, req, *insert).map_err(sql)?;
        }
        #[cfg(test)]
        if self.fail_before_commit {
            return Err(Refusal::Store(StoreError::Unreadable {
                file: FILE.into(),
                reason: "fault injected before commit".into(),
            }));
        }
        tx.commit().map_err(sql)?;
        Ok(out)
    }

    /// Creates the next requirement: the highest id plus one, deprecated
    /// included, inside the transaction (AC-2).
    pub fn create(&mut self, draft: Draft, who: Who, at: u64) -> Result<Requirement, Refusal> {
        self.change(|existing| {
            let made = create(existing, draft, who, at)?;
            Ok((vec![(made.clone(), true)], made))
        })
    }

    /// Updates a requirement; `version` (a page edit) must be the current
    /// one, else a conflict (AC-23).
    pub fn update(
        &mut self,
        id: ReqId,
        patch: Patch,
        who: Who,
        at: u64,
        version: Option<usize>,
    ) -> Result<Requirement, Refusal> {
        self.change(|existing| {
            let before = existing
                .iter()
                .find(|r| r.id == id)
                .ok_or(ReqError::NotFound(id))?;
            if let Some(version) = version
                && version != before.version()
            {
                return Err(Refusal::Conflict {
                    id,
                    current: before.version(),
                });
            }
            let next = update(before, patch, who, at, existing)?;
            Ok((vec![(next.clone(), false)], next))
        })
    }

    /// Imports a register into a project without requirements (AC-9): each
    /// requirement gets one history entry, who the file, note "import from
    /// <file>". Returns how many were imported.
    pub fn import(&mut self, items: Vec<Imported>, file: &str, at: u64) -> Result<usize, Refusal> {
        self.change(|existing| {
            if !existing.is_empty() {
                return Err(Refusal::NotEmpty);
            }
            let count = items.len();
            let writes = items
                .into_iter()
                .map(|item| {
                    let mut req = Requirement {
                        id: item.id,
                        text: item.text,
                        level: item.level,
                        parent: item.parent,
                        derived: item.derived,
                        status: item.status,
                        methods: item.methods,
                        history: Vec::new(),
                    };
                    let fields = imported_fields(&req);
                    req.history.push(Change {
                        who: Who::Import(file.to_owned()),
                        at,
                        fields,
                        note: format!("import from {file}"),
                    });
                    (req, true)
                })
                .collect::<Vec<_>>();
            // Parents are written before their children (foreign keys).
            let mut ordered = writes;
            ordered.sort_by_key(|(r, _)| (r.level == Level::Low, r.id));
            Ok((ordered, count))
        })
    }

    pub fn get(&self, id: ReqId) -> Result<Requirement, Refusal> {
        Self::read_all(&self.db)
            .map_err(sql)?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or(Refusal::Requirement(ReqError::NotFound(id)))
    }

    /// Every requirement, by id, with its history.
    pub fn all(&self) -> Result<Vec<Requirement>, Refusal> {
        Self::read_all(&self.db).map_err(sql)
    }

    /// Ranked search (REQ-043's rules): BM25 best first, ties by id; the
    /// filter applies to the ranked matches; at most `limit`.
    pub fn search(&self, text: &str, filter: &Filter, limit: usize) -> Result<Vec<Found>, Refusal> {
        let query = board::fts_query(text)?;
        let ranked: Vec<(u32, String)> = {
            let mut statement = self
                .db
                .prepare_cached(
                    "SELECT rowid, snippet(requirements_fts, 1, '[', ']', '...', 16) \
                     FROM requirements_fts WHERE requirements_fts MATCH ?1 \
                     ORDER BY bm25(requirements_fts, 10, 1), rowid",
                )
                .map_err(sql)?;
            statement
                .query_map([&query], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(sql)?
                .collect::<Result<_, _>>()
                .map_err(sql)?
        };
        let all = self.all()?;
        let mut found = Vec::new();
        for (number, snippet) in ranked {
            let Some(req) = all.iter().find(|r| r.id.0 == number) else {
                continue;
            };
            if filter.admits(req) {
                found.push(Found {
                    requirement: req.clone(),
                    snippet,
                });
            }
            if found.len() == limit {
                break;
            }
        }
        Ok(found)
    }

    /// The connection, for tests that check what the triggers refuse.
    #[cfg(test)]
    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }
}

/// An imported requirement's first entry: every field it sets.
fn imported_fields(req: &Requirement) -> Vec<FieldChange> {
    let mut fields = vec![
        (Field::Text, Some(req.text.clone())),
        (Field::Level, Some(req.level.as_str().to_owned())),
        (Field::Parent, req.parent.map(|p| p.to_string())),
        (Field::Derived, Some(super::yes_no(req.derived).to_owned())),
        (Field::Status, Some(req.status.as_str().to_owned())),
        (Field::Verification, Some(req.methods.to_string())),
    ];
    fields.retain(|(_, value)| value.is_some());
    fields
        .into_iter()
        .map(|(field, new)| FieldChange {
            field,
            old: None,
            new,
        })
        .collect()
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
