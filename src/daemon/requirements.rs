//! Requirement calls (REQ-044): a session's tools act on its own project
//! (its working directory as the bridge knows it); creating and updating
//! need the `requirements` or root role (AC-11). The admin page reads a
//! project's requirements and creates and edits them as the user. Each
//! project's `requirements.db` is opened on its first call and kept open,
//! as issues' stores are. Linked issues are read from, and written on, the
//! project's issues (REQ-043). Off the message loop.
use super::trace::{Built, Snapshot};
use super::{Control, now};
use crate::trace::{
    Gap, Mode,
    report::{Format, render},
};
use crate::{
    discovery::Session,
    domain::{Provider, SessionId},
    issues::{self, board},
    project_store::{self, StoreError},
    protocol::{Reply, Request},
    requirements::{
        Draft, Level, Methods, Patch, ReqError, ReqId, Requirement, Status, Who,
        label::Links,
        next_id, register,
        store::{FILE, Filter, Found, Refusal, ReqStore},
        view::{
            IssueLink, Ref, RequirementRow, RequirementView, TraceState, TraceSummary, Traced,
            Tree, table,
        },
    },
};
use anyhow::{Context, Result};
use links::{LinkEdit, LinkOutcome, Written, link_note, link_report, plan_links};
use std::path::Path;

mod links;

/// A project's store, or why it cannot be used.
pub(super) type Opened = std::result::Result<ReqStore, StoreError>;
/// A project's slot: empty until its store opened, or after an open that
/// found the database locked (tried again on the next call).
pub(super) type Slot = std::sync::Arc<tokio::sync::Mutex<Option<Opened>>>;

/// The store in `slot`, opened with `open` when empty; a lasting failure is
/// kept until restart, a locked database is tried again on the next call.
fn open_slot(
    slot: &mut Option<Opened>,
    open: impl FnOnce() -> Opened,
) -> std::result::Result<&mut ReqStore, StoreError> {
    let opened = match slot {
        Some(opened) => opened,
        None => match open() {
            Err(locked @ StoreError::Locked { .. }) => return Err(locked),
            opened => slot.insert(opened),
        },
    };
    opened.as_mut().map_err(|e| e.clone())
}

/// The calling session: a live parent session on this laptop, never the user.
fn caller<'a>(live: &'a [Session], sender: &str) -> Result<&'a Session> {
    let id = SessionId::parse(sender).context("Unknown sender")?;
    anyhow::ensure!(
        matches!(id.provider, Provider::Codex | Provider::Claude),
        "Requirement tools are for sessions; the user edits on the admin page"
    );
    live.iter()
        .find(|s| s.session_id == sender && s.host.is_none() && !s.is_subagent())
        .context("Requirement tools are for live sessions on this laptop")
}
/// The role a session needs to write requirements (AC-11).
pub const WRITER_ROLE: &str = "requirements";
/// The most issues one create links (AC-29).
const LINK_MAX: usize = 20;

fn may_write(role: Option<&str>) -> bool {
    role == Some(WRITER_ROLE) || crate::spawn::is_root(role)
}
fn req_id(text: &str) -> Result<ReqId> {
    Ok(ReqId::parse(text)?)
}
fn parent(text: Option<String>) -> Result<Option<ReqId>> {
    text.filter(|t| !t.is_empty())
        .map(|t| req_id(&t))
        .transpose()
}
fn methods(names: &[String]) -> Result<Methods> {
    Ok(Methods::new(
        names
            .iter()
            .map(|n| crate::requirements::Method::parse(n))
            .collect::<std::result::Result<Vec<_>, _>>()?,
    )?)
}
fn refusal(e: Refusal) -> anyhow::Error {
    anyhow::anyhow!("{e}")
}
/// The issue numbers naming `id`, and their links for the detail.
fn links(issues: &[issues::Issue], id: ReqId) -> Vec<IssueLink> {
    let id = id.to_string();
    issues
        .iter()
        .filter(|i| i.requirements.contains(&id))
        .map(|i| IssueLink {
            number: i.number,
            title: i.title.clone(),
            state: i.state.as_str().into(),
        })
        .collect()
}
fn row(
    req: &Requirement,
    snippet: Option<String>,
    issues: &[issues::Issue],
    traced: Option<&Built>,
) -> RequirementRow {
    let numbers = links(issues, req.id)
        .into_iter()
        .map(|l| l.number)
        .collect();
    RequirementRow::new(req, snippet, numbers, gap_codes(traced, req.id))
}
/// The gaps the trace found for `id`, as codes.
fn gap_codes(traced: Option<&Built>, id: ReqId) -> Vec<String> {
    traced
        .and_then(|b| b.trace.rows.iter().find(|r| r.id == id))
        .map(|r| r.gaps.iter().map(|g| g.code().to_owned()).collect())
        .unwrap_or_default()
}
/// What the trace says about `id` for its detail.
fn traced_view(traced: Option<&Built>, id: ReqId) -> Traced {
    let refs = |list: &[(String, u32)]| {
        list.iter()
            .map(|(file, line)| Ref {
                file: file.clone(),
                line: *line,
            })
            .collect()
    };
    match traced.and_then(|b| b.trace.rows.iter().find(|r| r.id == id)) {
        Some(r) => Traced {
            gaps: gap_codes(traced, id),
            code: refs(&r.code),
            tests: refs(&r.tests),
        },
        None => Traced::default(),
    }
}
/// The trace's state as a list or a detail shows it.
fn trace_state(now: &Snapshot) -> TraceState {
    TraceState {
        state: state_word(now).into(),
        as_of: now.last.as_ref().map(|b| b.as_of),
    }
}
fn state_word(now: &Snapshot) -> &'static str {
    match (&now.last, &now.failed, now.refreshing) {
        (_, _, true) => "building",
        (_, Some(_), false) => "failed",
        (Some(_), None, false) => "ready",
        (None, None, false) => "none",
    }
}
/// The trace summary on top of the Requirements tab (AC-22).
fn summary(now: &Snapshot) -> TraceSummary {
    let mut out = TraceSummary::none();
    out.state = state_word(now).into();
    out.error = now.failed.clone();
    if let Some(built) = &now.last {
        out.as_of = Some(built.as_of);
        for (gap, n) in built.trace.counts() {
            out.counts.insert(gap.code().to_owned(), n);
        }
        match &built.trace.mode {
            Mode::Graph => out.mode = Some("graph".into()),
            Mode::Annotation { reason } => {
                out.mode = Some("annotation".into());
                out.reason = Some(reason.clone());
            }
        }
    }
    out
}

/// A list's gap filter: from the trace, never an empty list read as "no
/// gaps" while there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gaps {
    All,
    Any,
    Only(Gap),
}
/// A list's filters, parsed.
struct Wanted {
    filter: Filter,
    gaps: Gaps,
    query: Option<String>,
    limit: usize,
}
fn gaps_filter(any: bool, gap: Option<String>) -> Result<Gaps> {
    Ok(match gap {
        Some(code) => Gaps::Only(
            Gap::parse(&code).with_context(|| format!("gap: {code} is not one of G-1..G-9"))?,
        ),
        None if any => Gaps::Any,
        None => Gaps::All,
    })
}
fn wanted(
    level: Option<String>,
    status: Option<String>,
    gaps: Gaps,
    query: Option<String>,
    limit: Option<usize>,
) -> Result<Wanted> {
    let query = query.filter(|q| !q.trim().is_empty());
    if let Some(query) = &query {
        // A refused query is refused even before the project has requirements.
        board::fts_query(query)?;
    }
    Ok(Wanted {
        filter: Filter {
            level: level.as_deref().map(Level::parse).transpose()?,
            status: status.as_deref().map(Status::parse).transpose()?,
        },
        gaps,
        query,
        limit: match limit {
            Some(_) => board::limit(limit)?,
            None => usize::MAX,
        },
    })
}

impl Control {
    /// Runs `work` on the requirements of `folder`: opened (and its id
    /// folder made) on first use when `create`, else `None` while it has none.
    pub(super) async fn with_requirements<T>(
        &self,
        folder: &Path,
        create: bool,
        work: impl FnOnce(&mut ReqStore) -> Result<T>,
    ) -> Result<Option<T>> {
        let slot = self
            .requirements
            .lock()
            .await
            .entry(folder.to_owned())
            .or_default()
            .clone();
        let mut slot = slot.lock().await;
        if slot.is_none() {
            let id = project_store::project_id(folder)?;
            let dir = self.data.join(&id);
            if !create && !dir.join(FILE).exists() {
                if dir.join(project_store::MARKER).exists() {
                    project_store::project_dir(&self.data, folder)?;
                }
                return Ok(None);
            }
        }
        let store = tokio::task::block_in_place(|| {
            open_slot(&mut slot, || {
                project_store::project_dir(&self.data, folder).and_then(|dir| ReqStore::open(&dir))
            })
        })
        .inspect_err(|e| eprintln!("Requirements of {} are refused: {e}", folder.display()))?;
        Ok(Some(tokio::task::block_in_place(|| work(store))?))
    }

    /// The project's issues (none while it has no issue store).
    pub(super) async fn project_issues(&self, folder: &Path) -> Result<Vec<issues::Issue>> {
        Ok(self
            .with_store(folder, false, |store| {
                store.all().map_err(|e| anyhow::anyhow!("{e}"))
            })
            .await?
            .unwrap_or_default())
    }

    /// A session allowed to write its project's requirements (AC-11).
    async fn writer<'a>(&self, live: &'a [Session], sender: &str) -> Result<&'a Session> {
        let session = caller(live, sender)?;
        let book = self.roles.lock().await.clone();
        // Roles are assigned by session name (REQ-026), so a session that
        // takes a role holder's name also writes requirements, and history
        // records the name; only root is bound to the session id (REQ-028).
        let role = self.acting_role(&book, session)?;
        anyhow::ensure!(
            may_write(role),
            "Only a session with the {WRITER_ROLE} or root role writes requirements; {} acts with {}",
            session.name,
            role.unwrap_or("no role")
        );
        Ok(session)
    }

    pub(super) async fn requirement_call(&self, request: Request) -> Result<Reply> {
        let live = self.live.borrow().clone();
        match request {
            Request::CreateRequirement {
                sender,
                text,
                level,
                parent: parent_id,
                derived,
                status,
                verification,
                issues: numbers,
                note,
            } => {
                let session = self.writer(&live, &sender).await?;
                let folder = project_store::spell(&session.cwd)?;
                let draft = Draft {
                    text,
                    level: level
                        .as_deref()
                        .map(Level::parse)
                        .transpose()?
                        .unwrap_or(Level::High),
                    parent: parent(parent_id)?,
                    derived,
                    status: status.as_deref().map(Status::parse).transpose()?,
                    methods: match verification {
                        Some(names) => methods(&names)?,
                        None => Methods::test(),
                    },
                    note,
                };
                let who = Who::Session(session.name.clone());
                let issue_who = issues::Who::Session(session.name.clone());
                let at = now()?;
                let id = self
                    .create_linked(&folder, &live, draft, who, issue_who, &numbers, at)
                    .await?;
                self.detail(&folder, id).await
            }
            Request::UpdateRequirement {
                sender,
                id,
                text,
                level,
                parent: parent_id,
                derived,
                status,
                verification,
                add_issues,
                remove_issues,
                note,
            } => {
                let session = self.writer(&live, &sender).await?;
                let folder = project_store::spell(&session.cwd)?;
                let id = req_id(&id)?;
                let patch = Patch {
                    text,
                    level: level.as_deref().map(Level::parse).transpose()?,
                    clear_parent: parent_id.as_deref() == Some(""),
                    parent: parent(parent_id)?,
                    derived,
                    status: status.as_deref().map(Status::parse).transpose()?,
                    methods: verification.as_deref().map(methods).transpose()?,
                    note: note.clone(),
                };
                let fields_change = patch
                    != Patch {
                        note: note.clone(),
                        ..Patch::default()
                    };
                let who = Who::Session(session.name.clone());
                let at = now()?;
                // The requirement and the issues to link exist before anything is written.
                let found = self
                    .with_requirements(&folder, false, |store| store.get(id).map_err(refusal))
                    .await?
                    .with_context(|| format!("{id} not found"))?;
                // Every issue edit is checked with the issues' own rules
                // before anything is written (AC-12).
                let issues_now = self.project_issues(&folder).await?;
                let edits = plan_links(&issues_now, id, &add_issues, &remove_issues, &note)
                    .map_err(|e| anyhow::anyhow!(e))?;
                // A field resent at its current value changes nothing; with
                // links to write that is not a refusal.
                let updated = if fields_change || edits.is_empty() {
                    let result = self
                        .with_requirements(&folder, false, |store| {
                            Ok(store.update(found.id, patch, who, at, None))
                        })
                        .await?
                        .with_context(|| format!("{id} not found"))?;
                    match result {
                        Ok(_) => true,
                        Err(Refusal::Requirement(ReqError::NothingToChange))
                            if !edits.is_empty() =>
                        {
                            false
                        }
                        Err(e) => return Err(refusal(e)),
                    }
                } else {
                    false
                };
                let written = if updated {
                    Written::Updated
                } else {
                    Written::Unchanged
                };
                let who = issues::Who::Session(session.name.clone());
                self.link_issues(&folder, &live, who, id, written, edits, &note, at)
                    .await?;
                self.detail(&folder, id).await
            }
            Request::ListRequirements {
                sender,
                level,
                status,
                gaps,
                query,
                limit,
            } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                let wanted = wanted(
                    level,
                    status,
                    gaps_filter(gaps, None)?,
                    query,
                    limit.or(Some(board::limit(None)?)),
                )?;
                // A gap filter waits for a current trace; else the rows
                // carry the gaps of the last one.
                let traced = match wanted.gaps {
                    Gaps::All => self.trace_now(&folder)?.last,
                    _ => Some(self.trace_fresh(&folder).await?),
                };
                let rows = self.rows(&folder, &wanted, traced.as_deref()).await?;
                Ok(Reply::RequirementList {
                    table: table(&rows),
                    rows,
                })
            }
            Request::ShowRequirement { sender, id } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                self.detail(&folder, req_id(&id)?).await
            }
            Request::Requirements {
                project,
                level,
                status,
                gap,
                gaps,
                query,
                limit,
            } => {
                let folder = project_store::spell(&project)?;
                let wanted = wanted(level, status, gaps_filter(gaps, gap)?, query, limit)?;
                // The page never waits for the trace (AC-22).
                let now = self.trace_now(&folder)?;
                anyhow::ensure!(
                    wanted.gaps == Gaps::All || now.last.is_some(),
                    "gaps need the trace; it is being built, try again shortly"
                );
                let rows = self.rows(&folder, &wanted, now.last.as_deref()).await?;
                let revision = self
                    .with_requirements(&folder, false, |store| {
                        Ok(store
                            .all()
                            .map_err(refusal)?
                            .iter()
                            .map(Requirement::version)
                            .sum())
                    })
                    .await?
                    .unwrap_or(0);
                Ok(Reply::Requirements {
                    tree: Tree {
                        projects: self.board_projects(&folder),
                        project: folder,
                        revision,
                        rows,
                        trace: trace_state(&now),
                    },
                })
            }
            Request::Requirement { project, id } => {
                let folder = project_store::spell(&project)?;
                self.detail(&folder, req_id(&id)?).await
            }
            Request::TraceSummary { project } => {
                let folder = project_store::spell(&project)?;
                Ok(Reply::TraceSummary {
                    trace: summary(&self.trace_now(&folder)?),
                })
            }
            Request::Trace { project, format } => {
                let folder = project_store::spell(&project)?;
                self.trace_report(&folder, format).await
            }
            Request::RequirementsExport { project } => {
                let folder = project_store::spell(&project)?;
                let all = self
                    .with_requirements(&folder, false, |store| store.all().map_err(refusal))
                    .await?
                    .unwrap_or_default();
                // Each requirement with the issues naming it (A-1, AC-27).
                let naming = self.project_issues(&folder).await?;
                let links = Links::from_issues(
                    naming.iter().map(|i| (i.number, i.requirements.as_slice())),
                );
                Ok(Reply::RequirementsExport {
                    text: register::export_with(&all, &links),
                })
            }
            Request::RequirementsImport {
                project,
                file,
                text,
            } => {
                let folder = project_store::spell(&project)?;
                let items = register::import(&text).with_context(|| file.clone())?;
                let at = now()?;
                let count = self
                    .with_requirements(&folder, true, |store| {
                        store.import(items, &file, at).map_err(refusal)
                    })
                    .await?
                    .context("The project has no requirement store")?;
                Ok(Reply::RequirementsImported { count })
            }
            Request::TraceRequirements { sender, format } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                self.trace_report(&folder, format).await
            }
            Request::UserSaveRequirement {
                project,
                id,
                version,
                text,
                level,
                parent: parent_id,
                derived,
                status,
                verification,
                issues: numbers,
                note,
            } => {
                let folder = project_store::spell(&project)?;
                anyhow::ensure!(
                    folder.is_dir(),
                    "{} no longer exists; its requirements are read-only",
                    folder.display()
                );
                let level = Level::parse(&level)?;
                let status = Status::parse(&status)?;
                let methods = methods(&verification)?;
                let parent = parent(parent_id)?;
                let at = now()?;
                let saved = match id {
                    None => {
                        anyhow::ensure!(version.is_none(), "version: a new requirement has none");
                        let draft = Draft {
                            text,
                            level,
                            parent,
                            derived,
                            status: Some(status),
                            methods,
                            note,
                        };
                        let id = self
                            .create_linked(
                                &folder,
                                &live,
                                draft,
                                Who::User,
                                issues::Who::User,
                                &numbers,
                                at,
                            )
                            .await?;
                        Ok(id)
                    }
                    Some(id) => {
                        anyhow::ensure!(
                            numbers.is_empty(),
                            "issues: only a new requirement links issues here; link an existing one from its issues"
                        );
                        let id = req_id(&id)?;
                        let version =
                            version.context("version: an edit carries the version it showed")?;
                        let patch = Patch {
                            text: Some(text),
                            level: Some(level),
                            parent,
                            clear_parent: parent.is_none(),
                            derived: Some(derived),
                            status: Some(status),
                            methods: Some(methods),
                            note,
                        };
                        self.with_requirements(&folder, false, |store| {
                            match store.update(id, patch, Who::User, at, Some(version)) {
                                Ok(req) => Ok(Ok(req.id)),
                                Err(conflict @ Refusal::Conflict { .. }) => {
                                    Ok(Err(conflict.to_string()))
                                }
                                Err(e) => Err(refusal(e)),
                            }
                        })
                        .await?
                        .with_context(|| format!("{id} not found"))?
                    }
                };
                match saved {
                    Ok(id) => self.detail(&folder, id).await,
                    Err(message) => Ok(Reply::Conflict { message }),
                }
            }
            other => anyhow::bail!("Not a requirement call: {other:?}"),
        }
    }

    /// The rows a list shows: ranked matches with a query, else every
    /// requirement by id.
    async fn rows(
        &self,
        folder: &Path,
        wanted: &Wanted,
        traced: Option<&Built>,
    ) -> Result<Vec<RequirementRow>> {
        let issues = self.project_issues(folder).await?;
        let keep = |row: &RequirementRow| match wanted.gaps {
            Gaps::All => true,
            Gaps::Any => !row.gaps.is_empty(),
            Gaps::Only(gap) => row.gaps.iter().any(|g| g == gap.code()),
        };
        Ok(self
            .with_requirements(folder, false, |store| {
                Ok(match &wanted.query {
                    Some(query) => store
                        .search(query, &wanted.filter, wanted.limit)
                        .map_err(refusal)?
                        .into_iter()
                        .map(
                            |Found {
                                 requirement,
                                 snippet,
                             }| {
                                row(&requirement, Some(snippet), &issues, traced)
                            },
                        )
                        .filter(keep)
                        .collect(),
                    None => store
                        .all()
                        .map_err(refusal)?
                        .iter()
                        .filter(|r| wanted.filter.admits(r))
                        .map(|r| row(r, None, &issues, traced))
                        .filter(keep)
                        .take(wanted.limit)
                        .collect(),
                })
            })
            .await?
            .unwrap_or_default())
    }

    async fn detail(&self, folder: &Path, id: ReqId) -> Result<Reply> {
        let issues = self.project_issues(folder).await?;
        let now = self.trace_now(folder)?;
        let traced = now.last.clone();
        let shown = self
            .with_requirements(folder, false, |store| {
                let all = store.all().map_err(refusal)?;
                let req = all
                    .iter()
                    .find(|r| r.id == id)
                    .with_context(|| format!("{id} not found"))?;
                Ok(RequirementView::new(
                    req,
                    &all,
                    links(&issues, id),
                    traced_view(traced.as_deref(), id),
                ))
            })
            .await?
            .with_context(|| format!("{id} not found"))?;
        Ok(Reply::Requirement {
            requirement: shown,
            trace: trace_state(&now),
        })
    }

    /// The report of `folder`'s trace as of now (`trace`, the tool).
    async fn trace_report(&self, folder: &Path, format: Option<String>) -> Result<Reply> {
        let format = match format.as_deref() {
            None => Format::Text,
            Some(f) => {
                Format::parse(f).with_context(|| format!("format: {f} is not text, md or csv"))?
            }
        };
        let built = self.trace_fresh(folder).await?;
        Ok(Reply::TraceReport {
            report: render(&built.trace, format),
            fails: built.trace.fails(),
        })
    }

    /// AC-29: creates a requirement and links `numbers` to it. Every link
    /// is planned with the next id before anything is written, so an unknown
    /// issue creates nothing (the refusal names it). The two stores are
    /// separate files, so a failure after the creation is reported step by
    /// step and never retried (as AC-12).
    #[allow(clippy::too_many_arguments)]
    async fn create_linked(
        &self,
        folder: &Path,
        live: &[Session],
        draft: Draft,
        who: Who,
        issue_who: issues::Who,
        numbers: &[u32],
        at: u64,
    ) -> Result<ReqId> {
        anyhow::ensure!(numbers.len() <= LINK_MAX, "issues: at most {LINK_MAX}");
        let note = draft.note.clone();
        let issues_now = if numbers.is_empty() {
            Vec::new()
        } else {
            let all = self
                .with_requirements(folder, false, |store| store.all().map_err(refusal))
                .await?
                .unwrap_or_default();
            let issues_now = self.project_issues(folder).await?;
            plan_links(&issues_now, next_id(&all), numbers, &[], &note)
                .map_err(|e| anyhow::anyhow!(e))?;
            issues_now
        };
        let made = self
            .with_requirements(folder, true, |store| {
                store.create(draft, who, at).map_err(refusal)
            })
            .await?
            .context("The project's requirements cannot be opened")?;
        if numbers.is_empty() {
            return Ok(made.id);
        }
        // Another create may have taken the peeked id: plan again with the
        // real one (pure; only the id's length can change the outcome).
        let edits = plan_links(&issues_now, made.id, numbers, &[], &note).map_err(|e| {
            anyhow::anyhow!(
                "{} created; no issue linked: {e}. Nothing else was changed; check the issues before trying again.",
                made.id
            )
        })?;
        self.link_issues(
            folder,
            live,
            issue_who,
            made.id,
            Written::Created,
            edits,
            &note,
            at,
        )
        .await?;
        Ok(made.id)
    }

    /// AC-12: writes the checked `edits` on the issues in order, each in
    /// that issue's history (`who`: the session, or the user). The first
    /// failure stops the rest, and the reply names every step; nothing is
    /// retried.
    #[allow(clippy::too_many_arguments)]
    async fn link_issues(
        &self,
        folder: &Path,
        live: &[Session],
        who: issues::Who,
        id: ReqId,
        written: Written,
        edits: Vec<LinkEdit>,
        note: &str,
        at: u64,
    ) -> Result<()> {
        let names: Vec<String> = live
            .iter()
            .filter(|s| s.host.is_none() && !s.is_subagent())
            .filter(|s| project_store::spell(&s.cwd).is_ok_and(|cwd| cwd == folder))
            .map(|s| s.name.clone())
            .collect();
        let mut outcomes: Vec<LinkOutcome> = Vec::new();
        let mut failed = false;
        for edit in edits {
            if failed {
                outcomes.push(LinkOutcome::NotTried(edit));
                continue;
            }
            let who = who.clone();
            let names = names.clone();
            let note = link_note(id, edit.adding, note);
            let (number, adding, id_text) = (edit.number, edit.adding, id.to_string());
            // The delta is applied to the issue as it is inside its own write
            // transaction, never a list planned earlier: a link made
            // meanwhile is kept.
            let written = self
                .with_store(folder, false, move |store| {
                    store
                        .link_requirement(number, &id_text, adding, note, who, at, &|n| {
                            names.iter().any(|l| l == n)
                        })
                        .map(|_| ())
                        .map_err(|e| anyhow::anyhow!("{e}"))
                })
                .await
                .and_then(|r| r.context("The project has no issues"));
            match written {
                Ok(()) => outcomes.push(LinkOutcome::Done(edit)),
                Err(e) => {
                    failed = true;
                    outcomes.push(LinkOutcome::Failed(edit, format!("{e:#}")));
                }
            }
        }
        anyhow::ensure!(!failed, "{}", link_report(id, written, &outcomes));
        Ok(())
    }
}
