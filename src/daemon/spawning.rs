//! Starting and closing sessions for the user and for root sessions (REQ-028).
use super::{Control, Event};
use crate::{
    discovery::Session,
    projects,
    protocol::Reply,
    roles,
    spawn::{
        self, Agent, Caller, SpawnSettings,
        choice::{self, RunChoice},
        process,
        service::Launch,
    },
    store,
};
use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// Request the event owner's caller snapshot over the control boundary.
async fn request_caller_sessions(
    events: &tokio::sync::mpsc::Sender<Event>,
    sender: Option<&str>,
) -> Result<Vec<Session>> {
    let (reply, result) = tokio::sync::oneshot::channel();
    events
        .send(Event::CallerSessions {
            sender: sender.map(str::to_owned),
            reply,
        })
        .await?;
    let Reply::Sessions { sessions, .. } =
        result.await.context("Bridge stopped before answering")??.0
    else {
        anyhow::bail!("Could not list the caller's local sessions");
    };
    Ok(sessions)
}

/// A terminal window opened and not yet claimed by its launch process.
pub(super) struct Pending {
    /// The agent, model and effort resolved at the start (REQ-045): what
    /// the launch runs is what the start reported.
    pub(super) choice: RunChoice,
    /// Authorization origin, fixed after root/project validation.
    pub(super) origin: spawn::RunOrigin,
    /// The Run settings validated before opening or stopping a client.
    pub(super) settings: SpawnSettings,
    pub(super) cwd: PathBuf,
    pub(super) name: String,
    pub(super) prompt: String,
    pub(super) opened: Instant,
    /// The role it starts with, for its launch record (REQ-049).
    pub(super) role: String,
    /// The start's own extra flags (REQ-049; empty for a plain start).
    pub(super) flags: String,
    /// A restart: the conversation it continues (REQ-049).
    pub(super) resume: Option<spawn::launch::ResumeLaunch>,
}
pub(super) const CLAIM_WINDOW: Duration = Duration::from_secs(120);

/// What a start was launched with, for its launch record (REQ-049).
fn launch_record(
    pending: &Pending,
    now: u64,
    client_pid: Option<u32>,
) -> spawn::launch::LaunchRecord {
    let (model, effort) = crate::protocol::Chosen::of(&pending.choice);
    spawn::launch::LaunchRecord {
        agent: pending.choice.agent(),
        role: pending.role.clone(),
        model,
        effort,
        by_user: pending.origin.is_user(),
        flags: pending.flags.clone(),
        cwd: pending.cwd.clone(),
        name: pending.name.clone(),
        prompt: pending.prompt.clone(),
        last_seen: now,
        client_pid,
        closed_at: None,
    }
}

/// A start as asked (REQ-028, REQ-045): see `Request::Spawn`.
pub(super) struct Start {
    pub sender: Option<String>,
    pub project: Option<String>,
    pub agent: Option<Agent>,
    pub role: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub note: Option<String>,
}

fn resolve_start_directory(
    caller: Option<&Session>,
    project: Option<String>,
    sessions: &[Session],
) -> Result<PathBuf> {
    match (caller, project) {
        (Some(own), _) => Ok(own.cwd.clone()),
        (None, Some(project)) if Path::new(&project).is_absolute() => {
            std::fs::canonicalize(&project)
                .ok()
                .filter(|path| path.is_dir())
                .with_context(|| format!("{project} is not a directory"))
        }
        (None, Some(project)) => {
            let mut dirs: Vec<&PathBuf> = sessions
                .iter()
                .filter(|session| session.project == project)
                .map(|session| &session.cwd)
                .collect();
            dirs.sort();
            dirs.dedup();
            match dirs.as_slice() {
                [one] => Ok((*one).clone()),
                [] => anyhow::bail!(
                    "No live session in #{project} on this laptop shows its directory; give the directory instead"
                ),
                _ => anyhow::bail!(
                    "#{project} is in several directories; give the directory instead"
                ),
            }
        }
        (None, None) => anyhow::bail!("Name the project or directory to start in"),
    }
}

impl Control {
    /// Local live sessions (parents), as the event loop last saw them.
    pub(super) async fn local_sessions(&self) -> Result<Vec<Session>> {
        let Reply::Sessions { sessions, .. } = self
            .ask(|reply| Event::List {
                sender: None,
                project: None,
                reply,
            })
            .await??
            .0
        else {
            anyhow::bail!("Could not list the sessions");
        };
        Ok(sessions)
    }

    /// A single event refreshes and validates the caller, then returns all
    /// local sessions from that same snapshot (#82 B-8). A watcher result
    /// cannot remove a newly discovered caller between two listing requests.
    async fn sessions_for(&self, sender: Option<&str>) -> Result<Vec<Session>> {
        request_caller_sessions(&self.events, sender).await
    }

    /// The caller and the session it is, if any.
    async fn caller(&self, sender: Option<&str>, sessions: &[Session]) -> Result<Option<Session>> {
        match sender {
            None => Ok(None),
            Some(sender) => sessions
                .iter()
                .find(|s| s.session_id == sender)
                .cloned()
                .map(Some)
                .context("The calling session is not live on this laptop"),
        }
    }

    pub(super) async fn spawn(&self, start: Start, from_page: bool) -> Result<Reply> {
        let Start {
            sender,
            project,
            agent,
            role,
            model,
            effort,
            note,
        } = start;
        let sessions = self.sessions_for(sender.as_deref()).await?;
        let caller = self.caller(sender.as_deref(), &sessions).await?;
        // The user's settings and words come only from the admin page: the
        // CLI and the control socket are open to any program of the account.
        let by_user = caller.is_none() && from_page;
        if !by_user && note.as_deref().is_some_and(|n| !n.trim().is_empty()) {
            return Err(spawn::SpawnError::NoteFromAgent.into());
        }
        let book = self.roles.lock().await.clone();
        let role = book
            .role(&role)
            .with_context(|| format!("No role named {role}"))?
            .clone();
        // The agent, model and effort: the start's own, else the role's
        // defaults (REQ-045), checked before any window opens.
        let choice = choice::resolve(
            agent,
            model.as_deref(),
            effort.as_deref(),
            &book.defaults_of(&role.name),
        )?;
        // A root session starts in its own directory; the user names a
        // project (by name, where its live sessions share one directory) or
        // a directory.
        let cwd = resolve_start_directory(caller.as_ref(), project, &sessions)?;
        let project = crate::discovery::project_name(&cwd);
        let live = sessions.iter().filter(|s| s.cwd == cwd).count();
        let own_dir = caller
            .as_ref()
            .map(|c| c.cwd.to_string_lossy().into_owned());
        let who = match (&caller, &own_dir) {
            (Some(own), Some(dir)) => Caller::Session {
                role: self.acting_role(&book, own)?,
                project: dir,
            },
            _ => Caller::User,
        };
        spawn::may_spawn(who, &cwd.to_string_lossy(), &role.name, live)?;
        self.observe_headroom(&cwd, "start").await;

        let settings = self.spawn_settings.lock().await.clone();
        // Bad run settings are reported before a window opens.
        let origin = if by_user {
            spawn::RunOrigin::User
        } else if caller.is_some() {
            spawn::RunOrigin::RootAgent
        } else {
            spawn::RunOrigin::Unattended
        };
        spawn::run_args_with_launch_flags(&settings, origin, true, &choice, &[])?;
        // Decisions go to the master the user chose (by its session), else to
        // the user in the project's channel: never to a session that merely
        // has the name.
        let chosen = self
            .channels
            .lock()
            .await
            .get(&project)
            .and_then(|c| c.master_session.clone());
        let found = chosen.and_then(|id| sessions.iter().find(|s| s.session_id == id));
        let roots = match found {
            Some(master) => self.root_holders(std::slice::from_ref(master)).await,
            None => Default::default(),
        };
        let decisions = match found {
            Some(master) => spawn::Decisions::Master {
                name: master.name.clone(),
                session_id: master.session_id.clone(),
                root: roots.contains(&master.session_id),
            },
            None => spawn::Decisions::User {
                address: crate::discovery::Session::in_channel(&self.user, &project).session_id,
            },
        };
        let (project_goal, release_goal) = self.start_goals(&cwd).await;
        let prompt = spawn::with_goals(
            spawn::first_prompt(
                &roles::assignment_message(&role),
                note.as_deref(),
                &decisions,
            ),
            project_goal.as_deref(),
            release_goal.as_ref(),
        );
        crate::domain::validate_message(&prompt)?;
        let short = spawn::short_name(&project, &settings);
        let token = Uuid::new_v4();
        let name = {
            let mut pending = self.pending.lock().await;
            pending.retain(|_, p| p.opened.elapsed() < CLAIM_WINDOW);
            let name = {
                let names = self
                    .names
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
                let taken = spawn::taken_names(
                    &sessions,
                    pending.values().map(|p| p.name.as_str()),
                    &names,
                );
                spawn::next_name(&short, &role.name, taken)
            };
            pending.insert(
                token,
                Pending {
                    choice: choice.clone(),
                    origin,
                    settings: settings.clone(),
                    cwd: cwd.clone(),
                    name: name.clone(),
                    prompt,
                    opened: Instant::now(),
                    role: role.name.clone(),
                    flags: String::new(),
                    resume: None,
                },
            );
            name
        };
        let previous = {
            let mut book = self.roles.lock().await;
            let previous = book.role_of(&name).map(str::to_owned);
            let next = book.assign(&name, Some(&role.name))?;
            store::write_json(&self.roles_file, &next)?;
            *book = next;
            previous
        };
        let launch = Launch {
            argv: spawn::launch_argv(
                &std::env::current_exe()?,
                token,
                self.launch_state.as_deref(),
            ),
            title: name.clone(),
        };
        let opened = match (self.spawners)(settings.terminal) {
            Ok(spawner) => spawner
                .open(&launch)
                .await
                .with_context(|| format!("Could not open {}", spawner.place())),
            Err(e) => Err(e),
        };
        if let Err(e) = opened {
            if e.is::<crate::spawn::service::UncertainOpen>() {
                return Err(e);
            }
            self.pending.lock().await.remove(&token);
            let mut book = self.roles.lock().await;
            let next = book.assign(&name, previous.as_deref())?;
            store::write_json(&self.roles_file, &next)?;
            *book = next;
            return Err(e);
        }
        let (model, effort) = crate::protocol::Chosen::of(&choice);
        Ok(Reply::Spawned {
            name,
            project,
            agent: choice.agent(),
            role: role.name,
            model,
            effort,
        })
    }

    pub(super) fn last_sessions(&self) -> Vec<Session> {
        self.live.borrow().clone()
    }

    pub(super) async fn projects(&self) -> Result<Reply> {
        let sessions = self.last_sessions();
        let book = self.roles.lock().await.clone();
        let chosen: std::collections::BTreeMap<String, String> = self
            .channels
            .lock()
            .await
            .iter()
            .filter_map(|(p, c)| c.master.clone().map(|m| (p.clone(), m)))
            .collect();
        // Remembered projects whose folder still exists and is not scratch
        // (REQ-038); the folder check runs here, off the message loop.
        let remembered: std::collections::BTreeSet<std::path::PathBuf> = self
            .remembered
            .borrow()
            .iter()
            .filter(|dir| !projects::is_scratch(dir, &self.scratch_roots, &self.homes))
            .filter(|dir| dir.is_dir())
            .cloned()
            .collect();
        let stars = self.stars.lock().await.clone();
        let roots = self.root_holders(&sessions).await;
        Ok(Reply::Projects {
            projects: projects::projects(&sessions, &remembered, &stars, &book, &chosen, &roots),
        })
    }

    /// Star or unstar a project's folder, kept in `stars.json` (REQ-040).
    pub(super) async fn set_star(&self, dir: std::path::PathBuf, starred: bool) -> Result<Reply> {
        {
            let mut stars = self.stars.lock().await;
            let next = projects::star(&stars, &dir, starred)?;
            if next != *stars {
                store::write_json(&self.stars_file, &next)?;
                *stars = next;
            }
        }
        self.projects().await
    }

    pub(super) async fn set_master(&self, project: String, name: Option<String>) -> Result<Reply> {
        crate::domain::validate_project(&project)?;
        anyhow::ensure!(
            !project.contains('/'),
            "A project is named here, not given as a path"
        );
        let chosen = match name {
            None => None,
            Some(name) => Some(
                self.last_sessions()
                    .into_iter()
                    .find(|s| s.project == project && s.name.eq_ignore_ascii_case(&name))
                    .with_context(|| format!("No live session named {name} in #{project}"))?,
            ),
        };
        {
            let mut channels = self.channels.lock().await;
            match chosen {
                Some(session) => {
                    let settings = channels.entry(project).or_default();
                    settings.master = Some(session.name);
                    settings.master_session = Some(session.session_id);
                }
                None => {
                    if let Some(settings) = channels.get_mut(&project) {
                        settings.master = None;
                        settings.master_session = None;
                    }
                    channels.retain(|_, s| s != &crate::protocol::ChannelSettings::default());
                }
            }
            store::write_json(&self.channels_file, &*channels)?;
        }
        self.projects().await
    }

    /// The role a calling session acts with: its name's role, except that
    /// root counts only for the session that holds it itself (REQ-028).
    pub(super) fn acting_role<'a>(
        &self,
        book: &'a crate::roles::RoleBook,
        own: &Session,
    ) -> Result<Option<&'a str>> {
        let names = self
            .names
            .lock()
            .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
        Ok(match book.role_of(&own.name) {
            Some(role)
                if spawn::is_root(Some(role))
                    && !spawn::holds_root(book, &names, &own.session_id, &own.name) =>
            {
                None
            }
            role => role,
        })
    }

    /// The claim of a started session must come from its launch: the
    /// connecting process (by the socket's peer credentials, not the request)
    /// is the one it names, and runs exactly `<this executable> launch
    /// <token> [<state>]`. The token alone, visible in the window's command
    /// line, binds nothing. Windows gives no peer process, so it is not
    /// checked there.
    pub(super) async fn verify_claimant(
        &self,
        peer: Option<u32>,
        token: Uuid,
        pid: u32,
    ) -> Result<()> {
        if !cfg!(unix) {
            return Ok(());
        }
        anyhow::ensure!(
            peer == Some(pid),
            "A started session is claimed only by its own launch process"
        );
        let expected = spawn::launch_argv(
            &std::env::current_exe()?,
            token,
            self.launch_state.as_deref(),
        )
        .join(" ");
        anyhow::ensure!(
            process::command_line(pid).await? == expected,
            "Process {pid} is not the launch of this session"
        );
        Ok(())
    }

    pub(super) async fn claim(&self, token: Uuid, pid: u32) -> Result<Reply> {
        let app_server = self.app_server();
        // Held until the launch is recorded under its process, so a start in
        // between never finds its name free (REQ-028); pending, then names,
        // as spawn() takes them.
        let mut waiting = self.pending.lock().await;
        let mut pending = waiting
            .remove(&token)
            .filter(|p| p.opened.elapsed() < CLAIM_WINDOW)
            .context("This launch is unknown or expired; start the session again")?;
        let settings = pending.settings.clone();
        let now = super::now()?;
        // A new Codex start on the app server gets its thread from the
        // bridge (#82): the app server, not the client, holds the thread, so
        // the session cannot be bound by its process. One decision with the
        // --remote of its run arguments (B-2); unix only, where the app-server
        // calls exist and the launch execs the agent.
        let creates_thread = cfg!(unix)
            && pending.resume.is_none()
            && pending.choice.agent() == spawn::Agent::Codex
            && spawn::runs_remote(&settings, pending.origin.is_user(), app_server);
        // A restart keeps its session id, name and record (REQ-049); a new
        // start is named, and recorded once its session is seen.
        if pending.resume.is_none() {
            let mut names = self
                .names
                .lock()
                .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
            if creates_thread {
                // B-1: the name stays taken while its thread is made.
                names.claimed.insert(pending.name.clone(), now);
            } else {
                names.pids.insert(
                    pid,
                    spawn::Launched {
                        name: pending.name.clone(),
                        claimed_at: now,
                        record: Some(Box::new(launch_record(&pending, now, None))),
                    },
                );
            }
        }
        if let Some(resume) = &pending.resume {
            self.reclaim_client(&resume.resume.session_id(), pid)?;
        }
        drop(waiting);
        if creates_thread {
            pending.resume = Some(self.create_thread(&pending, pid, now).await?);
        }
        let run_args = spawn::run_args_with_launch_flags(
            &settings,
            pending.origin,
            app_server,
            &pending.choice,
            &spawn::split_flags(&pending.flags)?,
        )?;
        if pending.origin != spawn::RunOrigin::Unattended
            && pending.choice.agent() == spawn::Agent::Codex
            && spawn::runs_remote(&settings, pending.origin.is_user(), app_server)
            && let Some(spawn::launch::ResumeLaunch {
                resume: spawn::launch::Resume::Codex { thread },
                ..
            }) = &pending.resume
            && let Some(permissions) = spawn::permissions::from_args(&run_args)?
        {
            crate::codex_wake::set_permissions(
                &crate::codex_wake::control_socket(&self.codex_home),
                thread,
                &pending.cwd,
                &permissions,
            )
            .await
            .context(
                "Could not apply the selected Run permissions; the Codex client was not started",
            )?;
        }
        Ok(Reply::Launch {
            run_args,
            agent: pending.choice.agent(),
            cwd: pending.cwd,
            name: pending.name,
            prompt: pending.prompt,
            resume: pending.resume,
        })
    }

    /// Creates and names the thread of a new Codex start on the app server,
    /// outside every lock (B-1), and binds the start's name to it: in
    /// `names.json` at once, and its launch record (with the client's pid,
    /// unix only, B-2) from the next round. The name's reservation ends
    /// either way; a failure binds nothing and fails the start (OQ-1).
    async fn create_thread(
        &self,
        pending: &Pending,
        pid: u32,
        now: u64,
    ) -> Result<spawn::launch::ResumeLaunch> {
        let (model, effort) = crate::protocol::Chosen::of(&pending.choice);
        let created = crate::codex_wake::create_thread(
            &crate::codex_wake::control_socket(&self.codex_home),
            &pending.cwd.to_string_lossy(),
            model.as_ref().map(|m| m.value.as_str()),
            effort.as_ref().map(|e| e.value.as_str()),
            &pending.name,
        )
        .await;
        let mut names = self
            .names
            .lock()
            .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
        let thread = match created {
            Ok(thread) => thread,
            Err(why) => {
                names.claim_failed(&pending.name, spawn::ClaimFailure::NoThread);
                anyhow::bail!(
                    "The Codex app server did not create the session's thread: {why}. Start the session again."
                );
            }
        };
        let session_id = format!("codex:{thread}");
        let mut next = names.clone();
        next.sessions
            .insert(session_id.clone(), pending.name.clone());
        if let Err(e) = store::write_json(&self.data.join("names.json"), &next) {
            // The thread exists and will be listed under the name: keep it
            // reserved until then, so no start in between takes it too.
            names.claim_failed(&pending.name, spawn::ClaimFailure::ThreadMade);
            return Err(e.context("Could not record the session's name; start the session again"));
        }
        // The client is the launch process itself: on unix the launch execs
        // the agent (B-2), and only unix creates threads.
        let client_pid = Some(pid);
        next.bound_records
            .push((session_id, launch_record(pending, now, client_pid)));
        *names = next;
        Ok(spawn::launch::ResumeLaunch {
            resume: spawn::launch::Resume::Codex { thread },
            prompt: Some(pending.prompt.clone()),
        })
    }

    fn reclaim_client(&self, session_id: &str, pid: u32) -> Result<()> {
        let mut launches = self
            .launches
            .lock()
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
        let Some(record) = launches
            .sessions
            .get(session_id)
            .and_then(|record| spawn::launch::reclaimed(record, pid))
        else {
            return Ok(());
        };
        let mut next = launches.clone();
        next.sessions.insert(session_id.to_owned(), record);
        if let Err(e) = store::write_json(&self.data.join(super::LAUNCHES), &next) {
            eprintln!("Writing {} failed; kept in memory: {e:#}", super::LAUNCHES);
        }
        *launches = next;
        Ok(())
    }

    pub(super) async fn close(&self, sender: Option<String>, session_id: String) -> Result<Reply> {
        let sessions = self.sessions_for(sender.as_deref()).await?;
        let caller = self.caller(sender.as_deref(), &sessions).await?;
        let target = sessions
            .iter()
            .find(|s| s.session_id == session_id)
            .context(
                "That session is not live on this laptop; close a paired laptop's session there",
            )?;
        let book = self.roles.lock().await.clone();
        let own_dir = caller
            .as_ref()
            .map(|c| c.cwd.to_string_lossy().into_owned());
        let who = match (&caller, &own_dir) {
            (Some(own), Some(dir)) => Caller::Session {
                role: self.acting_role(&book, own)?,
                project: dir,
            },
            _ => Caller::User,
        };
        // A session that really holds root is never closed (REQ-057); one
        // that only took a root session's name is not protected.
        let target_stop = {
            let names = self
                .names
                .lock()
                .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
            spawn::stop::stoppable(&book, &names, target)
        };
        let proof = spawn::may_close(who, &target.cwd.to_string_lossy(), target_stop)?;
        if target.status == spawn::launch::DID_NOT_COME_BACK {
            // Serialize with the previous launch's claim. Never signal the
            // shared app server or a PID from an old discovery snapshot.
            let mut waiting = self.pending.lock().await;
            let (target, _) = self
                .recoverable(&session_id)
                .await?
                .map_err(anyhow::Error::from)?;
            let thread = crate::domain::SessionId::parse(&session_id)?.id;
            let socket = crate::codex_wake::control_socket(&self.codex_home);
            match crate::codex_wake::interrupt(&socket, &thread).await {
                Ok(crate::codex_wake::Interrupt::Interrupted(_))
                | Ok(crate::codex_wake::Interrupt::NoActiveTurn) => {}
                Ok(crate::codex_wake::Interrupt::Refused(why)) => anyhow::bail!(
                    "Codex did not stop the running turn of {}: {why}; nothing was closed",
                    target.name
                ),
                Err(e) => anyhow::bail!(
                    "Codex did not stop the running turn of {}: {e:#}; nothing was closed",
                    target.name
                ),
            }
            self.mark_closed(&session_id, Some(super::now()?))?;
            waiting.retain(|_, pending| {
                pending
                    .resume
                    .as_ref()
                    .is_none_or(|resume| resume.resume.session_id() != session_id)
            });
            self.events.send(Event::Closed { session_id }).await?;
            return Ok(Reply::Closed { name: target.name });
        }
        // One process may carry several sessions (a shared Codex app server):
        // ending it would end them all.
        anyhow::ensure!(
            !spawn::stop::is_shared(&proof, &sessions),
            "{} shares its process with other sessions; close it in its terminal",
            target.name
        );
        let line = process::command_line(proof.pid()).await?;
        // The subcommand rule of is_client_of guards a client: its line holds
        // its prompt, which may name the app server.
        anyhow::ensure!(
            proof.is_client() || !line.contains("app-server"),
            "{} runs in the shared Codex app server; close it in its terminal",
            target.name
        );
        if proof.is_client() {
            // Its own client (#82): only the resume of this thread, never a
            // reused pid; the running turn stops first, or the app server
            // would go on with it out of sight.
            let thread = crate::domain::SessionId::parse(&target.session_id)?.id;
            anyhow::ensure!(
                spawn::launch::is_client_of(&line, &self.codex, &thread),
                "{} has no Codex client of its own any more; close it in its terminal",
                target.name
            );
            let socket = crate::codex_wake::control_socket(&self.codex_home);
            match crate::codex_wake::interrupt(&socket, &thread).await {
                Ok(crate::codex_wake::Interrupt::Interrupted(_))
                | Ok(crate::codex_wake::Interrupt::NoActiveTurn) => {}
                Ok(crate::codex_wake::Interrupt::Refused(why)) => anyhow::bail!(
                    "Codex did not stop the running turn of {}: {why}; nothing was closed",
                    target.name
                ),
                Err(e) => anyhow::bail!(
                    "Codex did not stop the running turn of {}: {e:#}; nothing was closed",
                    target.name
                ),
            }
            // B-5: the app server keeps the thread loaded after its client
            // ends, so the session leaves the list now, before the signal;
            // delivery, wake and steer then treat it as ended.
            self.mark_closed(&target.session_id, Some(super::now()?))?;
            self.events
                .send(Event::Closed {
                    session_id: target.session_id.clone(),
                })
                .await?;
        }
        let client = proof.is_client();
        if let Err(e) = process::terminate(proof).await {
            if client {
                // Not ended after all: listed again from the next round.
                self.mark_closed(&target.session_id, None)?;
            }
            return Err(e);
        }
        Ok(Reply::Closed {
            name: target.name.clone(),
        })
    }

    /// Marks the launch record of `session_id` as closed by the bridge at
    /// `at`, or unmarks it (#82 B-5). A failed write is logged and kept in
    /// memory, as for every launch record.
    fn mark_closed(&self, session_id: &str, at: Option<u64>) -> Result<()> {
        let mut launches = self
            .launches
            .lock()
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
        let Some(record) = launches.sessions.get(session_id) else {
            return Ok(());
        };
        let mut next = launches.clone();
        next.sessions.insert(
            session_id.to_owned(),
            spawn::launch::marked_closed(record, at),
        );
        if let Err(e) = store::write_json(&self.data.join(super::LAUNCHES), &next) {
            eprintln!("Writing {} failed; kept in memory: {e:#}", super::LAUNCHES);
        }
        *launches = next;
        Ok(())
    }

    /// What a session the user starts with `role` would run (REQ-045): the
    /// role's defaults with the given values, as the spawn would resolve them.
    pub(super) async fn spawn_preview(
        &self,
        role: String,
        project: Option<String>,
        agent: Option<Agent>,
        model: Option<String>,
        effort: Option<String>,
    ) -> Result<Reply> {
        let defaults = {
            let book = self.roles.lock().await;
            let role = book
                .role(&role)
                .with_context(|| format!("No role named {role}"))?;
            book.defaults_of(&role.name)
        };
        let choice = choice::resolve(agent, model.as_deref(), effort.as_deref(), &defaults)?;
        let settings = self.spawn_settings.lock().await.clone();
        // A bad extra flag is the preview's error, as it would be the start's.
        spawn::run_args(&settings, true, self.app_server(), &choice)?;
        let (model, effort) = crate::protocol::Chosen::of(&choice);
        let headroom = match project {
            Some(project) => {
                let sessions = self.sessions_for(None).await?;
                let folder = resolve_start_directory(None, Some(project), &sessions)?;
                self.headroom_for(&folder).await
            }
            None => self.unknown_headroom("No project selected").await,
        };
        Ok(Reply::SpawnPreview {
            agent: choice.agent(),
            model,
            effort,
            command: spawn::preview(&settings, self.app_server(), &choice),
            headroom,
        })
    }

    pub(super) async fn spawn_settings_reply(&self) -> Reply {
        settings_reply(self.spawn_settings.lock().await.clone(), self.app_server())
    }

    pub(super) async fn save_spawn_settings(
        &self,
        project: Option<String>,
        short_name: Option<String>,
        terminal: Option<spawn::Terminal>,
        claude: Option<spawn::ClaudeRun>,
        codex: Option<spawn::CodexRun>,
        headroom: Option<crate::usage::headroom::Thresholds>,
    ) -> Result<Reply> {
        let mut settings = self.spawn_settings.lock().await;
        let mut next: SpawnSettings = settings.clone();
        if let Some(project) = project {
            crate::domain::validate_project(&project)?;
            match short_name {
                Some(short) => {
                    spawn::validate_short_name(&short)?;
                    next.short_names.insert(project, short);
                }
                None => {
                    next.short_names.remove(&project);
                }
            }
        }
        if let Some(terminal) = terminal {
            next.terminal = terminal;
        }
        if let Some(claude) = claude {
            next.claude = claude;
        }
        if let Some(codex) = codex {
            next.codex = codex;
        }
        if let Some(headroom) = headroom {
            crate::usage::headroom::check_thresholds(&headroom).map_err(anyhow::Error::msg)?;
            next.headroom = headroom;
        }
        for agent in [Agent::Claude, Agent::Codex] {
            spawn::run_args(&next, true, true, &RunChoice::plain(agent))?;
        }
        store::write_json(&self.spawn_file, &next)?;
        *settings = next;
        Ok(settings_reply(settings.clone(), self.app_server()))
    }

    /// Fills the run settings from the user's zsh aliases, when the user
    /// asks (REQ-034); admin page only.
    /// The user's Codex app server is there: a Codex session started now
    /// would run on it (`--remote`), as decided again at launch.
    pub(super) fn app_server(&self) -> bool {
        crate::codex_wake::control_socket(&self.codex_home).exists()
    }
    pub(super) async fn import_aliases(&self) -> Result<Reply> {
        let output = spawn::process::shell_aliases().await;
        let mut settings = self.spawn_settings.lock().await;
        let mut next = settings.clone();
        spawn::import_aliases(&output, &mut next);
        store::write_json(&self.spawn_file, &next)?;
        *settings = next;
        Ok(settings_reply(settings.clone(), self.app_server()))
    }
}

/// The settings with the command each agent would run, for the Run tab.
fn settings_reply(settings: SpawnSettings, app_server: bool) -> Reply {
    let preview = [Agent::Claude, Agent::Codex]
        .into_iter()
        .map(|agent| {
            (
                agent.program().to_owned(),
                spawn::preview(&settings, app_server, &RunChoice::plain(agent)),
            )
        })
        .collect();
    Reply::SpawnSettings {
        settings,
        preview,
        app_server,
    }
}

#[cfg(test)]
#[path = "spawning_tests.rs"]
mod tests;
