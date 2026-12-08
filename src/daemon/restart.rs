//! Restarting a session the bridge started (REQ-049), admin page only:
//! every check first (R-3), then the session is marked restarting, ends
//! (SIGTERM, 10 s, never SIGKILL), and a new terminal resumes the same
//! conversation under the same session id.
use super::{Control, Event, now, spawning::Pending};
use crate::{
    discovery::Session,
    domain::SessionId,
    protocol::Reply,
    spawn::{
        self, Agent, choice,
        launch::{
            LaunchRecord, RestartRefusal, Resume, ResumeLaunch, StopFailure, restart_pick,
            stop_failure_text,
        },
        process,
        service::Launch,
        stop::Stoppable,
    },
    store,
};
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long a terminated session may take to exit (D-6).
const EXIT_WAIT: Duration = Duration::from_secs(10);

/// Values a preview or restart sets instead of the launch record's.
#[derive(Debug, Default)]
pub(super) struct Overrides {
    pub role: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub flags: Option<String>,
    pub resend: Option<bool>,
    pub prompt: Option<String>,
}

/// A checked restart: what it runs and records.
struct Plan {
    role: String,
    choice: spawn::choice::RunChoice,
    flags: String,
    prompt: Option<String>,
    run: Vec<String>,
    settings: spawn::SpawnSettings,
}

/// What the user asks a restart to change.
pub(super) struct Restart {
    pub session_id: String,
    pub pid: u32,
    pub role: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub flags: String,
    pub resend: bool,
    pub prompt: Option<String>,
}

impl Control {
    /// The session to restart, its launch record and the proof that it may
    /// be ended, or why it cannot be restarted (R-2): a session that holds
    /// root never is (REQ-057). Signals nothing.
    async fn restartable(
        &self,
        session_id: &str,
    ) -> Result<std::result::Result<(Session, LaunchRecord, Stoppable), RestartRefusal>> {
        let sessions = self.local_sessions().await?;
        let Some(target) = sessions
            .iter()
            // Listed but away: restarting, or a restart that did not come back.
            .find(|s| {
                s.session_id == session_id
                    && s.status != "restarting"
                    && s.status != spawn::launch::DID_NOT_COME_BACK
            })
            .cloned()
        else {
            let name = sessions
                .iter()
                .find(|s| s.session_id == session_id)
                .map_or_else(|| session_id.to_owned(), |s| s.name.clone());
            return Ok(Err(RestartRefusal::NotLive(name)));
        };
        if let Some(host) = &target.host {
            return Ok(Err(RestartRefusal::Paired {
                name: target.name.clone(),
                host: host.clone(),
            }));
        }
        let book = self.roles.lock().await.clone();
        let proof = {
            let names = self
                .names
                .lock()
                .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
            spawn::stop::stoppable(&book, &names, &target)
        };
        let proof = match proof {
            Ok(proof) => proof,
            Err(holds) => return Ok(Err(holds.into())),
        };
        let record = self
            .launches
            .lock()
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?
            .sessions
            .get(session_id)
            .cloned();
        let Some(record) = record else {
            return Ok(Err(RestartRefusal::NoRecord));
        };
        if spawn::stop::is_shared(&proof, &sessions) {
            return Ok(Err(RestartRefusal::SharedProcess(target.name.clone())));
        }
        // A process that has just ended (discovery has not caught up yet,
        // for example right after a restart) is not live.
        let Ok(line) = process::command_line(proof.pid()).await else {
            return Ok(Err(RestartRefusal::NotLive(target.name.clone())));
        };
        if proof.is_client() {
            // A Codex client of the app server is restarted by ending its own
            // client (#82), only the resume of this thread; the new client
            // resumes the same thread, so its turn is not stopped.
            let thread = crate::domain::SessionId::parse(&target.session_id)?.id;
            if !spawn::launch::is_client_of(&line, &self.codex, &thread) {
                return Ok(Err(RestartRefusal::NoClient(target.name.clone())));
            }
        } else if line.contains("app-server") {
            return Ok(Err(RestartRefusal::AppServer(target.name.clone())));
        }
        Ok(Ok((target, record, proof)))
    }

    /// A failed remote Codex restart has no client to signal. The launch
    /// record and the dead recorded client identify the recoverable thread.
    pub(super) async fn recoverable(
        &self,
        session_id: &str,
    ) -> Result<std::result::Result<(Session, LaunchRecord), RestartRefusal>> {
        let sessions = self.local_sessions().await?;
        let Some(target) = sessions
            .into_iter()
            .find(|s| s.session_id == session_id && s.status == spawn::launch::DID_NOT_COME_BACK)
        else {
            return Ok(Err(RestartRefusal::NotLive(session_id.to_owned())));
        };
        let book = self.roles.lock().await.clone();
        {
            let names = self
                .names
                .lock()
                .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
            if let Err(holds) = spawn::stop::stoppable(&book, &names, &target) {
                return Ok(Err(holds.into()));
            }
        }
        let record = self
            .launches
            .lock()
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?
            .sessions
            .get(session_id)
            .cloned();
        let Some(record) = record else {
            return Ok(Err(RestartRefusal::NoRecord));
        };
        if record.agent != Agent::Codex
            || record.client_pid.is_none()
            || record.client_pid.is_some_and(crate::discovery::is_alive)
        {
            return Ok(Err(RestartRefusal::NotLive(target.name.clone())));
        }
        Ok(Ok((target, record)))
    }

    /// What a restart with `overrides` would run, checked as the restart
    /// checks it (D-b, R-3): preview and restart never disagree.
    async fn plan(&self, record: &LaunchRecord, overrides: Overrides) -> Result<Plan> {
        let book = self.roles.lock().await.clone();
        let role_name = overrides.role.unwrap_or_else(|| record.role.clone());
        let role = book
            .role(&role_name)
            .with_context(|| format!("No role named {role_name}"))?
            .clone();
        let model = restart_pick(overrides.model, record.model.as_ref());
        let effort = restart_pick(overrides.effort, record.effort.as_ref());
        let choice = choice::resolve(
            Some(record.agent),
            model.as_deref(),
            effort.as_deref(),
            &book.defaults_of(&role.name),
        )?;
        let flags = overrides.flags.unwrap_or_else(|| record.flags.clone());
        let extra = spawn::split_flags(&flags)?;
        spawn::check_flags(record.agent, &extra)?;
        let prompt = if overrides.resend.unwrap_or(false) {
            let prompt = overrides.prompt.unwrap_or_else(|| record.prompt.clone());
            crate::domain::validate_message(&prompt)?;
            Some(prompt)
        } else {
            None
        };
        let settings = self.spawn_settings.lock().await.clone();
        let run = spawn::run_args_with_launch_flags(
            &settings,
            spawn::RunOrigin::User,
            self.app_server(),
            &choice,
            &extra,
        )?;
        if record.agent == Agent::Codex && spawn::runs_remote(&settings, true, self.app_server()) {
            spawn::permissions::for_restart(&run)?;
        }
        Ok(Plan {
            role: role.name,
            choice,
            flags,
            prompt,
            run,
            settings,
        })
    }

    /// What the restart dialog shows (D-a, D-c): the record, the session's
    /// process id (a restart must name it), the command the restart would
    /// run with `overrides`, or why it cannot.
    pub(super) async fn restart_preview(
        &self,
        session_id: String,
        overrides: Overrides,
    ) -> Result<Reply> {
        let (target, record, pid) = match self.restartable(&session_id).await? {
            Ok((target, record, proof)) => (target, record, proof.pid()),
            Err(refused) => match self.recoverable(&session_id).await? {
                Ok((target, record)) => (target, record, 0),
                Err(why) => {
                    let reason = match why {
                        RestartRefusal::NotLive(_) => refused,
                        other => other,
                    };
                    return Ok(Reply::RestartPreview {
                        pid: 0,
                        record: None,
                        args: String::new(),
                        refused: Some(reason.to_string()),
                        error: None,
                    });
                }
            },
        };
        let (args, error) = match self.plan(&record, overrides).await {
            Ok(plan) => {
                let argv = spawn::launch::resume_argv(
                    &resume_of(&target, &record)?,
                    &plan.run,
                    plan.prompt.as_deref(),
                );
                let args = std::iter::once(record.agent.program().to_owned())
                    .chain(argv.iter().map(|w| spawn::display_word(w)))
                    .collect::<Vec<_>>()
                    .join(" ");
                (args, None)
            }
            Err(e) => (String::new(), Some(format!("{e:#}"))),
        };
        Ok(Reply::RestartPreview {
            pid,
            record: Some(record),
            args,
            refused: None,
            error,
        })
    }

    /// Restarts a session (R-1..R-7).
    pub(super) async fn user_restart(&self, restart: Restart) -> Result<Reply> {
        // Serialize a recovery with the previous token's claim. A claimant
        // records its pid while holding this same lock.
        let mut recovery = if restart.pid == 0 {
            Some(self.pending.lock().await)
        } else {
            None
        };
        let (target, record, proof) = if recovery.is_some() {
            let (target, record) = self
                .recoverable(&restart.session_id)
                .await?
                .map_err(anyhow::Error::from)?;
            (target, record, None)
        } else {
            let (target, record, proof) = self
                .restartable(&restart.session_id)
                .await?
                .map_err(anyhow::Error::from)?;
            (target, record, Some(proof))
        };
        // Zero identifies a failed restart with no process to signal.
        let pid = proof.as_ref().map_or(0, Stoppable::pid);
        // R-3: all checks before anything happens.
        if pid != restart.pid {
            return Ok(Reply::Conflict {
                message: RestartRefusal::Stale(target.name.clone()).to_string(),
            });
        }
        if restart.resend && restart.prompt.is_none() {
            anyhow::bail!("Give the prompt to send again");
        }
        let Plan {
            role,
            choice,
            flags,
            prompt,
            run: _,
            settings,
        } = self
            .plan(
                &record,
                Overrides {
                    role: Some(restart.role),
                    model: restart.model,
                    effort: restart.effort,
                    flags: Some(restart.flags),
                    resend: Some(restart.resend),
                    prompt: restart.prompt,
                },
            )
            .await?;
        let book = self.roles.lock().await.clone();
        let resume = resume_of(&target, &record)?;

        // R-4: away, not ended, from now on; then the process ends.
        if let Some(waiting) = recovery.as_mut() {
            waiting.retain(|_, pending| {
                pending
                    .resume
                    .as_ref()
                    .is_none_or(|resume| resume.resume.session_id() != target.session_id)
            });
        }
        let until = now()? + window_secs();
        self.events
            .send(Event::Restarting {
                session_id: target.session_id.clone(),
                name: target.name.clone(),
                pid,
                until: Some(until),
            })
            .await?;
        let cancel = || Event::Restarting {
            session_id: target.session_id.clone(),
            name: target.name.clone(),
            pid,
            // A failed recovery remains away with its messages pending.
            until: (pid == 0).then_some(0),
        };
        // Every failure from here on ends the window at once, so a session
        // that did not restart is not held as restarting.
        let stopped: Result<()> = async {
            let Some(proof) = proof else {
                return Ok(());
            };
            process::terminate(proof).await?;
            let started = Instant::now();
            while crate::discovery::is_alive(pid) {
                anyhow::ensure!(
                    started.elapsed() < EXIT_WAIT,
                    RestartRefusal::DidNotExit(target.name.clone())
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Ok(())
        }
        .await;
        if let Err(e) = stopped {
            self.events.send(cancel()).await?;
            let failure = match e.downcast_ref::<RestartRefusal>() {
                Some(RestartRefusal::DidNotExit(_)) => StopFailure::DidNotExit,
                _ => StopFailure::Other(format!("{e:#}")),
            };
            anyhow::bail!(stop_failure_text(
                &target.name,
                crate::discovery::is_alive(pid),
                &failure
            ));
        }

        let token = Uuid::new_v4();
        let resumed: Result<()> = async {
            // R-6: the role as chosen, and the record with the new values.
            if book.role_of(&target.name) != Some(role.as_str()) {
                let mut roles = self.roles.lock().await;
                let next = roles.assign(&target.name, Some(&role))?;
                store::write_json(&self.roles_file, &next)?;
                *roles = next;
            }
            let (model, effort) = crate::protocol::Chosen::of(&choice);
            {
                let mut launches = self
                    .launches
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
                let mut next = launches.clone();
                next.sessions.insert(
                    target.session_id.clone(),
                    LaunchRecord {
                        role: role.clone(),
                        model,
                        effort,
                        flags: flags.clone(),
                        prompt: prompt.clone().unwrap_or_else(|| record.prompt.clone()),
                        last_seen: now()?,
                        ..record.clone()
                    },
                );
                store::write_json(&self.data.join(super::LAUNCHES), &next)?;
                *launches = next;
            }

            // R-5: a terminal as for a start, resuming the same conversation.
            let launch = Launch {
                argv: spawn::launch_argv(
                    &std::env::current_exe()?,
                    token,
                    self.launch_state.as_deref(),
                ),
                title: target.name.clone(),
            };
            let pending = Pending {
                choice,
                origin: spawn::RunOrigin::User,
                settings: settings.clone(),
                cwd: record.cwd.clone(),
                name: target.name.clone(),
                prompt: prompt.clone().unwrap_or_default(),
                opened: Instant::now(),
                role: role.clone(),
                flags: flags.clone(),
                resume: Some(ResumeLaunch { resume, prompt }),
            };
            if let Some(waiting) = recovery.as_mut() {
                waiting.insert(token, pending);
            } else {
                self.pending.lock().await.insert(token, pending);
            }
            // Let the new terminal claim only after the old token is revoked.
            drop(recovery.take());
            let spawner = (self.spawners)(settings.terminal)?;
            spawner
                .open(&launch)
                .await
                .with_context(|| format!("Could not open {}", spawner.place()))
        }
        .await;
        if let Err(e) = resumed {
            drop(recovery.take());
            if e.is::<crate::spawn::service::UncertainOpen>() {
                return Err(e);
            }
            self.pending.lock().await.remove(&token);
            self.events.send(cancel()).await?;
            return Err(e.context(format!("{} ended and did not restart", target.name)));
        }
        Ok(Reply::Restarting { name: target.name })
    }
}

/// The conversation a restart continues: the same session id.
fn resume_of(target: &Session, record: &LaunchRecord) -> Result<Resume> {
    let id = SessionId::parse(&target.session_id)?.id;
    Ok(match record.agent {
        Agent::Claude => Resume::Claude {
            session: id,
            name: target.name.clone(),
        },
        Agent::Codex => Resume::Codex { thread: id },
        Agent::Antigravity => Resume::Antigravity { conversation: id },
    })
}

/// The restarting window (M-1); a debug build's tests may shorten it.
fn window_secs() -> u64 {
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("SESSION_BRIDGE_TEST_RESTART_WINDOW_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        return secs;
    }
    spawn::launch::RESTART_WINDOW_SECS
}
