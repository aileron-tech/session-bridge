//! Issue calls (REQ-043): a session's tools act on its own project (its
//! working directory as the bridge knows it, spelled as REQ-040 does); the
//! admin page reads a project's board and moves cards as the user, and
//! reads, checks and saves the project's workflow (REQ-048). Each
//! project's `issues.db` is opened on its first call and kept open; a
//! store that could not be opened refuses that project's calls until the
//! bridge restarts. Off the message loop.
use super::{Control, now};
use crate::{
    discovery::Session,
    domain::{Provider, SessionId},
    issues::{
        Move, Mover, Roster, StateId, Verdict, Who,
        board::{self, Filter},
        fields::{Edit, NewIssue},
        release::{self, Kind, ReleaseState, Version},
        rows::{self, OwnerFilter, RowFilter, RowsPage},
        store::SavedWorkflow,
        store::{FILE, IssueStore, Refusal},
        view::{
            Board, BoardProject, Card, IssueRow, IssueView, ReleaseRow, RequirementLink,
            RosterEntry, StateView,
        },
        working,
    },
    project_store::{self, StoreError},
    protocol::{Reply, Request},
    workflow::{self, Workflow, default_workflow},
};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A project's store, or why it cannot be used.
pub(super) type Opened = std::result::Result<IssueStore, StoreError>;
/// A project's slot: empty until its store opened, or after an open that
/// found the database locked (tried again on the next call).
pub(super) type Slot = std::sync::Arc<tokio::sync::Mutex<Option<Opened>>>;

/// The store in `slot`, opened with `open` when the slot is empty. A
/// failure that stays (unreadable, newer schema, collision) is kept until
/// restart; a locked database is not kept, so the next call tries again.
fn open_slot(
    slot: &mut Option<Opened>,
    open: impl FnOnce() -> Opened,
) -> std::result::Result<&mut IssueStore, StoreError> {
    let opened = match slot {
        Some(opened) => opened,
        None => match open() {
            Err(locked @ StoreError::Locked { .. }) => return Err(locked),
            opened => slot.insert(opened),
        },
    };
    opened.as_mut().map_err(|e| e.clone())
}

/// The calling session: a live parent session on this laptop, never the
/// user (AC-17).
fn caller<'a>(live: &'a [Session], sender: &str) -> Result<&'a Session> {
    let id = SessionId::parse(sender).context("Unknown sender")?;
    anyhow::ensure!(
        id.provider != Provider::User,
        "Issues are written by sessions; the user moves cards on the admin page"
    );
    live.iter()
        .find(|s| s.session_id == sender && s.host.is_none() && !s.is_subagent())
        .context("Issue tools are for live sessions on this laptop")
}
/// The live parent sessions of `folder` on this laptop.
fn project_sessions<'a>(
    live: &'a [Session],
    folder: &'a Path,
) -> impl Iterator<Item = &'a Session> {
    live.iter()
        .filter(|s| s.host.is_none() && !s.is_subagent())
        .filter(move |s| project_store::spell(&s.cwd).is_ok_and(|cwd| cwd == folder))
}
/// A state of `workflow` by its id.
fn state(workflow: &Workflow, text: &str) -> Result<StateId> {
    StateId::parse(text)
        .filter(|id| workflow.state(id).is_some())
        .with_context(|| {
            let ids: Vec<&str> = workflow.states.iter().map(|s| s.id.as_str()).collect();
            format!("Unknown state {text}; one of {}", ids.join(", "))
        })
}
/// Where a move goes: a state of `workflow`, or a release card's state
/// (REQ-052); the store checks which one the moved issue takes.
fn move_target(workflow: &Workflow, text: &str) -> Result<StateId> {
    match ReleaseState::ALL.into_iter().find(|s| s.as_str() == text) {
        Some(release) if workflow.state(&release.id()).is_none() => Ok(release.id()),
        _ => state(workflow, text),
    }
}
fn verdict(text: Option<String>) -> Result<Option<Verdict>> {
    text.map(|t| {
        Verdict::parse(&t).with_context(|| format!("Unknown result {t}; pass or not_pass"))
    })
    .transpose()
}
/// An empty name clears a session field.
/// A release version as a caller gives it: absent or empty is none.
fn given_version(text: Option<String>) -> Result<Option<Version>> {
    Ok(text
        .filter(|t| !t.is_empty())
        .map(|t| Version::parse(&t))
        .transpose()?)
}
fn session_field(value: Option<String>) -> Option<Option<String>> {
    value.map(|v| (!v.is_empty()).then_some(v))
}
/// A requirement's text as a title: its first line, at most 120 characters.
fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.chars().count() > 120 {
        format!("{}...", line.chars().take(117).collect::<String>())
    } else {
        line.to_owned()
    }
}
fn refusal(e: Refusal) -> anyhow::Error {
    anyhow::anyhow!("{e}")
}
fn view(store: &IssueStore, issue: crate::issues::Issue) -> Result<IssueView> {
    let workflow = store.workflow().map_err(refusal)?;
    let all = store.all().map_err(refusal)?;
    let state_of = |n: u32| board::state_of(&all, n);
    let blocked = board::is_blocked(&workflow, &issue, &state_of);
    let release_status = release::status(&workflow, &issue, &all);
    Ok(IssueView {
        release_status,
        ..IssueView::new(&workflow, issue, blocked)
    })
}

impl Control {
    /// Runs `work` on the store of `folder`: opened (and its id folder
    /// made) on first use when `create`, else `None` while it has none.
    pub(super) async fn with_store<T>(
        &self,
        folder: &Path,
        create: bool,
        work: impl FnOnce(&mut IssueStore) -> Result<T>,
    ) -> Result<Option<T>> {
        // One slot per project: a slow or locked database holds up only
        // its own project's calls.
        let slot = self
            .issues
            .lock()
            .await
            .entry(folder.to_owned())
            .or_default()
            .clone();
        let t87 = std::time::Instant::now();
        let mut slot = slot.lock().await;
        let t87_slot = t87.elapsed();
        if slot.is_none() {
            let id = project_store::project_id(folder)?;
            let dir = self.data.join(&id);
            if !create && !dir.join(FILE).exists() {
                // Nothing to read yet; a marker naming another folder still refuses.
                if dir.join(project_store::MARKER).exists() {
                    project_store::project_dir(&self.data, folder)?;
                }
                return Ok(None);
            }
        }
        let store = tokio::task::block_in_place(|| {
            open_slot(&mut slot, || {
                project_store::project_dir(&self.data, folder)
                    .and_then(|dir| IssueStore::open(&dir))
            })
        })
        .inspect_err(|e| eprintln!("Issues of {} are refused: {e}", folder.display()))?;
        let t87_open = t87.elapsed();
        let out = tokio::task::block_in_place(|| work(store));
        eprintln!(
            "T87 with_store slot={t87_slot:?} open={t87_open:?} total={:?} ok={}",
            t87.elapsed(),
            out.is_ok()
        );
        Ok(Some(out?))
    }

    pub(super) async fn issue_call(&self, request: Request) -> Result<Reply> {
        let live = self.live.borrow().clone();
        match request {
            Request::CreateIssue {
                sender,
                title,
                criteria,
                owner,
                reviewer,
                qa_owner,
                next_step,
                blocker,
                waits_for,
                requirements,
                priority,
                note,
                kind,
                version,
                release,
            } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                let roster = self.roster(&live, &folder).await?;
                let who = Who::Session(session.name.clone());
                let new = NewIssue {
                    title,
                    criteria,
                    owner,
                    reviewer,
                    qa_owner,
                    next_step,
                    blocker,
                    waits_for,
                    requirements,
                    priority,
                    note,
                    kind: kind
                        .as_deref()
                        .map(Kind::parse)
                        .transpose()?
                        .unwrap_or_default(),
                    version: given_version(version)?,
                    release: given_version(release)?,
                };
                let at = now()?;
                let shown = self
                    .with_store(&folder, true, |store| {
                        let issue = store.create_in(new, who, at, &roster).map_err(refusal)?;
                        view(store, issue)
                    })
                    .await?
                    .context("The project's issues cannot be opened")?;
                Ok(Reply::IssueShown { issue: shown })
            }
            Request::UpdateIssue {
                sender,
                number,
                title,
                criteria,
                owner,
                reviewer,
                qa_owner,
                next_step,
                blocker,
                waits_for,
                requirements,
                priority,
                note,
                release,
            } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                let roster = self.roster(&live, &folder).await?;
                let who = Who::Session(session.name.clone());
                let edit = Edit {
                    title,
                    criteria,
                    owner: session_field(owner),
                    reviewer: session_field(reviewer),
                    qa_owner: session_field(qa_owner),
                    next_step,
                    blocker,
                    waits_for: waits_for.map(|n| (n != 0).then_some(n)),
                    requirements,
                    priority,
                    note,
                    release: release.map(|v| given_version(Some(v))).transpose()?,
                };
                let at = now()?;
                let shown = self
                    .with_store(&folder, false, |store| {
                        let issue = store
                            .edit_in(number, edit, who, at, &roster)
                            .map_err(refusal)?;
                        view(store, issue)
                    })
                    .await?
                    .with_context(|| format!("Issue #{number} not found"))?;
                Ok(Reply::IssueShown { issue: shown })
            }
            Request::MoveIssue {
                sender,
                number,
                to,
                note,
                result,
                evidence,
                commit,
            } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                let workflow = self.workflow_of(&folder).await?;
                let change = Move {
                    to: move_target(&workflow, &to)?,
                    note,
                    result: verdict(result)?,
                    evidence,
                    commit,
                };
                // A role guard sees the role the session acts in; root only
                // when the session itself holds it (REQ-028).
                let roles = {
                    let book = self.roles.lock().await;
                    self.acting_role(&book, session)?
                        .map(str::to_owned)
                        .into_iter()
                        .collect()
                };
                let mover = Mover::new(Who::Session(session.name.clone()), roles);
                let roster = self.roster(&live, &folder).await?;
                let at = now()?;
                let shown = self
                    .with_store(&folder, false, |store| {
                        let issue = store
                            .move_issue_in(number, change, mover, at, None, &roster)
                            .map_err(refusal)?;
                        view(store, issue)
                    })
                    .await?
                    .with_context(|| format!("Issue #{number} not found"))?;
                Ok(Reply::IssueShown { issue: shown })
            }
            Request::ListIssues {
                sender,
                state: wanted,
                owner,
                blocked,
                include_closed,
                query,
                limit,
                kind,
                release,
            } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                let workflow = self.workflow_of(&folder).await?;
                let kind = kind.as_deref().map(Kind::parse).transpose()?;
                let filter = Filter {
                    state: wanted
                        .as_deref()
                        .map(|text| match kind {
                            Some(Kind::Release) => ReleaseState::ALL
                                .into_iter()
                                .find(|s| s.as_str() == text)
                                .map(ReleaseState::id)
                                .with_context(|| format!("Unknown release state {text}")),
                            _ => state(&workflow, text),
                        })
                        .transpose()?,
                    owner,
                    blocked,
                    include_closed,
                    kind,
                    release: given_version(release)?,
                };
                let limit = board::limit(limit)?;
                if let Some(query) = &query {
                    // A refused query is refused even before the project has issues.
                    board::fts_query(query)?;
                }
                let (rows, releases) = self
                    .with_store(&folder, false, |store| {
                        let releases = if kind.is_none() {
                            ReleaseRow::all(&workflow, &store.all().map_err(refusal)?, false)
                        } else {
                            Vec::new()
                        };
                        let rows = match &query {
                            Some(query) => store
                                .search(query, &filter, limit)
                                .map_err(refusal)?
                                .into_iter()
                                .map(|f| IssueRow::new(&f.issue, f.blocked, Some(f.snippet)))
                                .collect::<Vec<_>>(),
                            None => {
                                let all = store.all().map_err(refusal)?;
                                board::list(&workflow, &all, &filter)
                                    .into_iter()
                                    .take(limit)
                                    .map(|(i, blocked)| IssueRow::new(i, blocked, None))
                                    .collect()
                            }
                        };
                        Ok((rows, releases))
                    })
                    .await?
                    .unwrap_or_default();
                Ok(Reply::IssueList {
                    table: board::table(&rows),
                    rows,
                    releases,
                })
            }
            Request::ShowIssue { sender, number } => {
                let session = caller(&live, &sender)?;
                let folder = project_store::spell(&session.cwd)?;
                self.show(&folder, number).await
            }
            Request::Issue { project, number } => {
                let folder = project_store::spell(&project)?;
                let mut reply = self.show(&folder, number).await?;
                // The admin page's cross-reference section (A-1): each
                // linked requirement with its status and text.
                if let Reply::IssueShown { issue } = &mut reply {
                    issue.requirement_links = self
                        .requirement_links(&folder, &issue.issue.requirements)
                        .await;
                }
                Ok(reply)
            }
            Request::IssueRows {
                project,
                query,
                state: states,
                owner,
                requirement,
                release,
                sort,
                page,
            } => {
                let folder = project_store::spell(&project)?;
                let workflow = self.workflow_of(&folder).await?;
                let filter = RowFilter {
                    states: states
                        .iter()
                        .map(|text| state(&workflow, text))
                        .collect::<Result<_>>()?,
                    owner: owner.as_deref().map(OwnerFilter::parse),
                    requirement,
                    release: release.map(|r| (r != "-").then_some(r)),
                };
                filter.check()?;
                let query = query.filter(|q| !q.trim().is_empty());
                if let Some(query) = &query {
                    // Refused as `list_issues` refuses it (AC-35), store or not.
                    board::fts_query(query)?;
                }
                let found = self
                    .with_store(&folder, false, |store| {
                        let all = store.all().map_err(refusal)?;
                        let ranked = query
                            .as_deref()
                            .map(|q| store.ranked(q))
                            .transpose()
                            .map_err(refusal)?;
                        let state_of = |n: u32| board::state_of(&all, n);
                        let blocked =
                            |i: &crate::issues::Issue| board::is_blocked(&workflow, i, &state_of);
                        Ok(rows::select(
                            &workflow,
                            &all,
                            ranked.as_deref(),
                            &filter,
                            sort,
                            page,
                            &blocked,
                        ))
                    })
                    .await?
                    .unwrap_or(RowsPage {
                        rows: Vec::new(),
                        total: 0,
                        page: 0,
                        pages: 1,
                    });
                Ok(Reply::IssueRows {
                    rows: found.rows,
                    total: found.total,
                    page: found.page,
                    pages: found.pages,
                })
            }
            Request::Issues {
                project,
                include_closed,
                release,
            } => {
                self.board(&project, include_closed, given_version(release)?)
                    .await
            }
            Request::UserCreateRelease {
                project,
                version,
                title,
                criteria,
                note,
            } => {
                let folder = project_store::spell(&project)?;
                anyhow::ensure!(
                    folder.is_dir(),
                    "{} no longer exists; its issues are read-only",
                    folder.display()
                );
                let roster = self.roster(&live, &folder).await?;
                let new = NewIssue {
                    title,
                    criteria,
                    note,
                    kind: Kind::Release,
                    version: Some(Version::parse(&version)?),
                    ..NewIssue::default()
                };
                let at = now()?;
                let shown = self
                    .with_store(&folder, true, |store| {
                        let issue = store
                            .create_in(new, Who::User, at, &roster)
                            .map_err(refusal)?;
                        view(store, issue)
                    })
                    .await?
                    .context("The project's issues cannot be opened")?;
                Ok(Reply::IssueShown { issue: shown })
            }
            Request::UserMoveIssue {
                project,
                number,
                version,
                to,
                note,
                result,
                evidence,
                commit,
                assign,
            } => {
                let folder = project_store::spell(&project)?;
                anyhow::ensure!(
                    folder.is_dir(),
                    "{} no longer exists; its issues are read-only",
                    folder.display()
                );
                let workflow = self.workflow_of(&folder).await?;
                let change = Move {
                    to: move_target(&workflow, &to)?,
                    note,
                    result: verdict(result)?,
                    evidence,
                    commit,
                };
                // The rules bind the user's moves too (REQ-048 A-1, D-11).
                let roster = self.roster(&live, &folder).await?;
                let at = now()?;
                let moved = self
                    .with_store(&folder, false, |store| {
                        match store.user_move_in(number, change, at, version, &assign, &roster) {
                            Ok(issue) => Ok(Ok(view(store, issue)?)),
                            Err(conflict @ Refusal::Conflict { .. }) => {
                                Ok(Err(conflict.to_string()))
                            }
                            Err(e) => Err(refusal(e)),
                        }
                    })
                    .await?
                    .with_context(|| format!("Issue #{number} not found"))?;
                Ok(match moved {
                    Ok(issue) => Reply::IssueShown { issue },
                    Err(message) => Reply::Conflict { message },
                })
            }
            Request::Workflow { project } => {
                let folder = project_store::spell(&project)?;
                let known = self.role_names().await;
                let read = self
                    .with_store(&folder, false, |store| {
                        Ok((
                            store.saved_workflow().map_err(refusal)?,
                            store.state_counts().map_err(refusal)?,
                        ))
                    })
                    .await?;
                let (saved, counts) = read.unwrap_or_else(|| {
                    (
                        SavedWorkflow {
                            workflow: default_workflow(),
                            version: 0,
                            default: true,
                        },
                        BTreeMap::new(),
                    )
                });
                Ok(workflow_reply(saved, counts, &known))
            }
            Request::WorkflowCheck {
                project,
                workflow: next,
                moves,
            } => {
                let folder = project_store::spell(&project)?;
                let known = self.role_names().await;
                let known_role = |r: &str| known.iter().any(|k| k == r);
                let counts = self
                    .with_store(&folder, false, |store| {
                        store.state_counts().map_err(refusal)
                    })
                    .await?
                    .unwrap_or_default();
                Ok(
                    match workflow::plan_change(&next, &counts, &moves, &known_role) {
                        Ok(plan) => Reply::WorkflowCheck {
                            errors: Vec::new(),
                            warnings: plan.warnings,
                            moving: plan.moving,
                        },
                        Err(checked) => Reply::WorkflowCheck {
                            errors: checked.errors,
                            warnings: checked.warnings,
                            moving: workflow::removed_with_issues(&next, &counts),
                        },
                    },
                )
            }
            Request::UserSaveWorkflow {
                project,
                version,
                workflow: next,
                moves,
            } => {
                let folder = project_store::spell(&project)?;
                anyhow::ensure!(
                    folder.is_dir(),
                    "{} no longer exists; its issues are read-only",
                    folder.display()
                );
                let known = self.role_names().await;
                let known_role = |r: &str| known.iter().any(|k| k == r);
                let at = now()?;
                let saved = self
                    .with_store(&folder, true, |store| {
                        match store.save_workflow(version, next, &moves, at, &known_role) {
                            Ok(saved) => Ok(Ok((saved, store.state_counts().map_err(refusal)?))),
                            Err(conflict @ Refusal::WorkflowConflict { .. }) => {
                                Ok(Err(conflict.to_string()))
                            }
                            Err(Refusal::Workflow(problems)) => Err(anyhow::anyhow!(
                                "The workflow was not saved: {}",
                                problems
                                    .iter()
                                    .map(|p| p.text.as_str())
                                    .collect::<Vec<_>>()
                                    .join("; ")
                            )),
                            Err(e) => Err(refusal(e)),
                        }
                    })
                    .await?
                    .context("The project's issues cannot be opened")?;
                Ok(match saved {
                    Ok((saved, counts)) => workflow_reply(saved, counts, &known),
                    Err(message) => Reply::Conflict { message },
                })
            }
            Request::UserSetProjectGoal { project, goal } => {
                let folder = project_store::spell(&project)?;
                anyhow::ensure!(
                    folder.is_dir(),
                    "{} no longer exists; its issues are read-only",
                    folder.display()
                );
                let at = now()?;
                let goal = self
                    .with_store(&folder, goal.is_some(), |store| {
                        store.set_goal(goal.as_deref(), at).map_err(refusal)
                    })
                    .await?
                    .flatten();
                Ok(Reply::ProjectGoal { goal })
            }
            other => anyhow::bail!("Not an issue call: {other:?}"),
        }
    }

    /// The live parent sessions of `folder`, each with the role it acts in,
    /// as assignment rules see them (REQ-048 A-1): root only for the session
    /// that holds it.
    async fn roster(&self, live: &[Session], folder: &Path) -> Result<Roster> {
        let book = self.roles.lock().await;
        let sessions = project_sessions(live, folder)
            .map(|s| {
                Ok((
                    s.name.clone(),
                    self.acting_role(&book, s)?.map(str::to_owned),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Roster::new(sessions))
    }

    /// Sets each listed session's current issue from this laptop's issues
    /// (REQ-043 A-2 W-1, W-3, W-4, W-6): a local session's by its folder, a
    /// paired laptop's by its project name when exactly one folder here has
    /// that name. A live local session holding none that does not
    /// coordinate is marked `no_issue`. A project whose store cannot be
    /// read is logged and left unmarked; the listing never fails for it.
    pub(super) async fn mark_working(&self, sessions: &mut [Session]) {
        let mut local: Vec<PathBuf> = sessions
            .iter()
            .filter(|s| s.host.is_none())
            .filter_map(|s| project_store::spell(&s.cwd).ok())
            .collect();
        // Only a paired laptop's session needs the projects kept here.
        if sessions.iter().any(|s| s.host.is_some()) {
            local.extend(
                project_store::known_projects(&self.data)
                    .into_iter()
                    .map(|(_, f)| f),
            );
        }
        local.sort();
        local.dedup();
        let folder_of = |s: &Session| -> Option<PathBuf> {
            if s.agent == Provider::User || s.is_subagent() {
                return None;
            }
            match &s.host {
                None => project_store::spell(&s.cwd).ok(),
                Some(_) => {
                    let mut named = local
                        .iter()
                        .filter(|f| crate::discovery::project_name(f) == s.project);
                    match (named.next(), named.next()) {
                        (Some(one), None) => Some(one.clone()),
                        _ => None,
                    }
                }
            }
        };
        let folders: Vec<Option<PathBuf>> = sessions.iter().map(folder_of).collect();
        let mut wanted: Vec<&PathBuf> = folders.iter().flatten().collect();
        wanted.sort();
        wanted.dedup();
        let mut read = BTreeMap::new();
        for folder in wanted {
            let issues = self
                .with_store(folder, false, |store| {
                    Ok((
                        store.workflow().map_err(refusal)?,
                        store.all().map_err(refusal)?,
                        store.goal().map_err(refusal)?,
                    ))
                })
                .await;
            match issues {
                Ok(found) => {
                    read.insert(
                        folder.clone(),
                        found.unwrap_or_else(|| (default_workflow(), Vec::new(), None)),
                    );
                }
                Err(e) => eprintln!("Working-on of {} is not shown: {e:#}", folder.display()),
            }
        }
        let book = self.roles.lock().await;
        for (session, folder) in sessions.iter_mut().zip(&folders) {
            let Some((workflow, all, goal)) = folder.as_ref().and_then(|f| read.get(f)) else {
                continue;
            };
            session.working_on = working::working_on(workflow, all, &session.name, goal.as_deref());
            let live_here = session.host.is_none() && session.pid != 0;
            let coordinates = match self.acting_role(&book, session) {
                Ok(role) => working::is_exempt(role),
                Err(e) => {
                    eprintln!("The role of {} is not known: {e:#}", session.name);
                    false
                }
            };
            session.no_issue = live_here && session.working_on.is_none() && !coordinates;
        }
    }

    /// The goals a session started in `cwd` reads first (REQ-043 A-2 W-11):
    /// the project's, and its current release's. A store that cannot be
    /// read is logged, and the session starts without them.
    pub(super) async fn start_goals(&self, cwd: &Path) -> (Option<String>, Option<working::Goal>) {
        let read = match project_store::spell(cwd) {
            Ok(folder) => {
                self.with_store(&folder, false, |store| {
                    let all = store.all().map_err(refusal)?;
                    Ok((
                        store.goal().map_err(refusal)?,
                        working::current_release_goal(&all),
                    ))
                })
                .await
            }
            Err(e) => Err(e.into()),
        };
        match read {
            Ok(goals) => goals.unwrap_or_default(),
            Err(e) => {
                eprintln!("Goals of {} are not given: {e:#}", cwd.display());
                (None, None)
            }
        }
    }

    /// The names of the roles, for a workflow's role warnings (V-6).
    async fn role_names(&self) -> Vec<String> {
        let book = self.roles.lock().await;
        book.roles.iter().map(|r| r.name.clone()).collect()
    }

    /// The workflow of `folder`'s issues: the default while it has no store.
    async fn workflow_of(&self, folder: &Path) -> Result<Workflow> {
        Ok(self
            .with_store(folder, false, |store| store.workflow().map_err(refusal))
            .await?
            .unwrap_or_else(default_workflow))
    }

    /// The requirements `ids` names, as the issue's cross-reference shows
    /// them: status and the text's first line from the project's
    /// requirements, nothing more for an id they do not hold.
    async fn requirement_links(&self, folder: &Path, ids: &[String]) -> Vec<RequirementLink> {
        if ids.is_empty() {
            return Vec::new();
        }
        // A refused requirements store keeps the card readable: the links
        // stay, bare, without status and text.
        let known = match self
            .with_requirements(folder, false, |store| {
                store.all().map_err(|e| anyhow::anyhow!("{e}"))
            })
            .await
        {
            Ok(known) => known.unwrap_or_default(),
            Err(error) => {
                eprintln!(
                    "Requirements of {} are not shown on its issues: {error}",
                    folder.display()
                );
                Vec::new()
            }
        };
        ids.iter()
            .map(|id| {
                let found = known.iter().find(|r| r.id.to_string() == *id);
                RequirementLink {
                    id: id.clone(),
                    label: id.clone(),
                    status: found.map(|r| r.status.as_str().to_owned()),
                    title: found.map(|r| first_line(&r.text)),
                }
            })
            .collect()
    }

    async fn show(&self, folder: &Path, number: u32) -> Result<Reply> {
        let shown = self
            .with_store(folder, false, |store| {
                let issue = store.get(number).map_err(refusal)?;
                view(store, issue)
            })
            .await?
            .with_context(|| format!("Issue #{number} not found"))?;
        Ok(Reply::IssueShown { issue: shown })
    }

    /// The Issues tab (AC-19..AC-21): the projects to choose from (this
    /// laptop's projects and every project with a store, a gone folder
    /// marked missing) and the chosen project's cards.
    async fn board(
        &self,
        project: &Path,
        include_closed: bool,
        release: Option<Version>,
    ) -> Result<Reply> {
        let folder = project_store::spell(project)?;
        let projects = self.board_projects(&folder);
        let read_only = !folder.is_dir();
        let roster = if read_only {
            Roster::default()
        } else {
            let live = self.live.borrow().clone();
            self.roster(&live, &folder).await?
        };
        let (workflow, all, goal) = self
            .with_store(&folder, false, |store| {
                Ok((
                    store.workflow().map_err(refusal)?,
                    store.all().map_err(refusal)?,
                    store.goal().map_err(refusal)?,
                ))
            })
            .await?
            .unwrap_or_else(|| (default_workflow(), Vec::new(), None));
        let state_of = |n: u32| board::state_of(&all, n);
        let filter = Filter {
            include_closed,
            ..Filter::default()
        };
        // Release cards are in the band above the lanes, not in a lane
        // (REQ-052 D-8); `release` narrows the lanes to its issues.
        let mut cards: Vec<Card> = all
            .iter()
            .filter(|i| i.kind == Kind::Issue)
            .filter(|i| {
                release
                    .as_ref()
                    .is_none_or(|r| i.release.as_ref() == Some(r))
            })
            .map(|i| (i, board::is_blocked(&workflow, i, &state_of)))
            .filter(|(i, _)| filter.include_closed || !workflow.is_final(&i.state))
            .map(|(i, blocked)| Card::new(&workflow, i, blocked, read_only))
            .collect();
        cards.sort_by_key(|c| (c.priority, c.number));
        Ok(Reply::IssueBoard {
            board: Board {
                projects,
                project: folder,
                revision: all.iter().map(|i| i.version()).sum(),
                closed_count: all
                    .iter()
                    .filter(|i| i.kind == Kind::Issue && workflow.is_final(&i.state))
                    .count(),
                cards,
                states: StateView::all(&workflow),
                roster: RosterEntry::all(&roster),
                releases: ReleaseRow::all(&workflow, &all, include_closed),
                goal,
            },
        })
    }
    /// The projects to choose from on the Issues and Requirements tabs:
    /// this laptop's projects, remembered ones, and every project with a
    /// store, a gone folder marked missing; `folder` is always listed.
    pub(super) fn board_projects(&self, folder: &Path) -> Vec<BoardProject> {
        let mut folders: Vec<PathBuf> = self
            .live
            .borrow()
            .iter()
            .filter(|s| s.host.is_none() && !s.is_subagent())
            .filter_map(|s| project_store::spell(&s.cwd).ok())
            .collect();
        folders.extend(
            self.remembered
                .borrow()
                .iter()
                .filter_map(|d| project_store::spell(d).ok()),
        );
        folders.extend(
            project_store::known_projects(&self.data)
                .into_iter()
                .map(|(_, f)| f),
        );
        folders.push(folder.to_owned());
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .filter_map(|f| {
                Some(BoardProject {
                    id: project_store::project_id(&f).ok()?,
                    name: crate::discovery::project_name(&f),
                    missing: !f.is_dir(),
                    folder: f,
                })
            })
            .collect()
    }
}

/// The `workflow` reply, with the saved workflow's warnings and, should it
/// no longer validate, its errors (also logged).
fn workflow_reply(
    saved: SavedWorkflow,
    counts: BTreeMap<StateId, usize>,
    known: &[String],
) -> Reply {
    let known_role = |r: &str| known.iter().any(|k| k == r);
    let workflow::Checked { errors, warnings } = workflow::validate(&saved.workflow, &known_role);
    if !errors.is_empty() {
        eprintln!(
            "The saved workflow (version {}) is not valid: {}",
            saved.version,
            errors
                .iter()
                .map(|p| p.text.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    Reply::Workflow {
        workflow: saved.workflow,
        version: saved.version,
        default: saved.default,
        counts,
        warnings,
        errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /* REQ-043: a database locked by another program when the bridge first
    opens it refuses that call as locked and is opened on the next call; a
    failure that stays (here an unreadable file) is kept, so the file is
    never opened for writing again. */
    #[test]
    fn retries_a_locked_open_and_keeps_lasting_failures() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("p");
        crate::platform::ensure_private_dir(&dir).unwrap();
        let path = dir.join(FILE);
        crate::platform::private_options()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let holder = rusqlite::Connection::open(&path).unwrap();
        holder.execute_batch("BEGIN IMMEDIATE;").unwrap();
        let mut slot = None;
        let first = open_slot(&mut slot, || IssueStore::open(&dir))
            .err()
            .unwrap();
        assert_eq!(
            first.to_string(),
            "issues.db is locked; nothing was changed"
        );
        assert!(slot.is_none(), "a lock is not kept");
        holder.execute_batch("ROLLBACK;").unwrap();
        drop(holder);
        assert!(open_slot(&mut slot, || IssueStore::open(&dir)).is_ok());
        assert!(matches!(slot, Some(Ok(_))));

        let mut kept = None;
        let unreadable = || {
            Err(StoreError::Unreadable {
                file: FILE.into(),
                reason: "file is not a database".into(),
            })
        };
        assert!(open_slot(&mut kept, unreadable).is_err());
        let again = open_slot(&mut kept, || panic!("a kept failure is never opened again"));
        assert_eq!(
            again.err().unwrap().to_string(),
            "issues.db: file is not a database"
        );
    }
}
