//! Requirement calls (REQ-044): a session's tools act on its own project
//! (its working directory as the bridge knows it); creating and updating
//! need the `requirements` or root role (AC-11). The admin page reads a
//! project's requirements and creates and edits them as the user. Each
//! project's `requirements.db` is opened on its first call and kept open,
//! as issues' stores are. Linked issues are read from, and written on, the
//! project's issues (REQ-043). Off the message loop.
use super::{Control, now};
use crate::{
    discovery::Session,
    domain::{Provider, SessionId},
    issues::{self, board},
    project_store::{self, StoreError},
    protocol::{Reply, Request},
    requirements::{
        Draft, Level, Methods, Patch, ReqError, ReqId, Requirement, Status, Who,
        store::{FILE, Filter, Found, Refusal, ReqStore},
        view::{
            IssueLink, RequirementRow, RequirementView, TraceState, TraceSummary, Traced, Tree,
            table,
        },
    },
};
use anyhow::{Context, Result};
use links::{LinkEdit, LinkOutcome, link_report, plan_links};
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
        id.provider != Provider::User,
        "Requirement tools are for sessions; the user edits on the admin page"
    );
    live.iter()
        .find(|s| s.session_id == sender && s.host.is_none() && !s.is_subagent())
        .context("Requirement tools are for live sessions on this laptop")
}
/// The role a session needs to write requirements (AC-11).
pub const WRITER_ROLE: &str = "requirements";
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
fn row(req: &Requirement, snippet: Option<String>, issues: &[issues::Issue]) -> RequirementRow {
    let numbers = links(issues, req.id)
        .into_iter()
        .map(|l| l.number)
        .collect();
    RequirementRow::new(req, snippet, numbers, Vec::new())
}

/// A list's filters, parsed.
struct Wanted {
    filter: Filter,
    query: Option<String>,
    limit: usize,
}
fn wanted(
    level: Option<String>,
    status: Option<String>,
    gaps: bool,
    query: Option<String>,
    limit: Option<usize>,
) -> Result<Wanted> {
    // No trace exists before stage 3: a gap filter is refused, never an
    // empty list an agent would read as "no gaps".
    anyhow::ensure!(!gaps, "gaps need the trace (stage 3)");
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
    async fn with_requirements<T>(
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
    async fn project_issues(&self, folder: &Path) -> Result<Vec<issues::Issue>> {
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
                let at = now()?;
                let made = self
                    .with_requirements(&folder, true, |store| {
                        store.create(draft, who, at).map_err(refusal)
                    })
                    .await?
                    .context("The project's requirements cannot be opened")?;
                self.detail(&folder, made.id).await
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
                self.link_issues(&folder, &live, session, id, updated, edits, &note, at)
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
                    gaps,
                    query,
                    limit.or(Some(board::limit(None)?)),
                )?;
                let rows = self.rows(&folder, &wanted).await?;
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
                let wanted = wanted(level, status, gaps || gap.is_some(), query, limit)?;
                let rows = self.rows(&folder, &wanted).await?;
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
                        trace: TraceState::none(),
                    },
                })
            }
            Request::Requirement { project, id } => {
                let folder = project_store::spell(&project)?;
                self.detail(&folder, req_id(&id)?).await
            }
            Request::TraceSummary { project } => {
                project_store::spell(&project)?;
                // The trace (stage 3) is not built yet.
                Ok(Reply::TraceSummary {
                    trace: TraceSummary::none(),
                })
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
                        let made = self
                            .with_requirements(&folder, true, |store| {
                                store.create(draft, Who::User, at).map_err(refusal)
                            })
                            .await?
                            .context("The project's requirements cannot be opened")?;
                        Ok(made.id)
                    }
                    Some(id) => {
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
    async fn rows(&self, folder: &Path, wanted: &Wanted) -> Result<Vec<RequirementRow>> {
        let issues = self.project_issues(folder).await?;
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
                                row(&requirement, Some(snippet), &issues)
                            },
                        )
                        .collect(),
                    None => store
                        .all()
                        .map_err(refusal)?
                        .iter()
                        .filter(|r| wanted.filter.admits(r))
                        .take(wanted.limit)
                        .map(|r| row(r, None, &issues))
                        .collect(),
                })
            })
            .await?
            .unwrap_or_default())
    }

    async fn detail(&self, folder: &Path, id: ReqId) -> Result<Reply> {
        let issues = self.project_issues(folder).await?;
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
                    Traced::default(),
                ))
            })
            .await?
            .with_context(|| format!("{id} not found"))?;
        Ok(Reply::Requirement {
            requirement: shown,
            trace: TraceState::none(),
        })
    }

    /// AC-12: writes the checked `edits` on the issues in order, each in
    /// that issue's history (who the session). The first failure stops the
    /// rest, and the reply names every step; nothing is retried.
    #[allow(clippy::too_many_arguments)]
    async fn link_issues(
        &self,
        folder: &Path,
        live: &[Session],
        session: &Session,
        id: ReqId,
        updated: bool,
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
            let who = issues::Who::Session(session.name.clone());
            let names = names.clone();
            let note = if note.is_empty() {
                format!("{} {id}", if edit.adding { "links" } else { "unlinks" })
            } else {
                note.to_owned()
            };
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
        anyhow::ensure!(!failed, "{}", link_report(id, updated, &outcomes));
        Ok(())
    }
}
