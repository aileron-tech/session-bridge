//! Scheduled runs that never stack a post on an unread one (REQ-025), and
//! the team table a kickoff carries (REQ-031).
use super::{Control, Event, Target, now};
use crate::{
    discovery::Session,
    domain::{self, SessionId},
    mentions::Member,
    protocol::{LastRunView, MessageView, Reply, Request},
    schedule::runs::{self, RunPost, ScheduleRun, Unread},
    store,
    team::{self, LastMessage, TeamRow},
    usage,
};
use anyhow::{Context, Result};
use std::{
    collections::{BTreeMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};
use uuid::Uuid;

/// The message size limit a team table must fit in.
const MESSAGE_LIMIT: usize = 16_000;

/// The user's team snapshot template, in the config folder (REQ-031 A-1).
pub(super) const TEMPLATE: &str = "report-templates/team-snapshot.md";

/// Templates already reported as unused, by file content: each reason is
/// logged once per content and process, not on every kickoff (R-7).
static TEMPLATE_REPORTS: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(Mutex::default);

/// Logs why the template at `path` is not used, once per `content` (the
/// file's bytes, or `None` when it cannot be read).
fn report_template(path: &Path, content: Option<&[u8]>, reason: &str) {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    reason.hash(&mut hasher);
    let first = TEMPLATE_REPORTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(hasher.finish());
    if first {
        eprintln!(
            "Team snapshot template {} is not used ({reason}); the built-in layout is",
            path.display()
        );
    }
}

impl Control {
    async fn recent_messages(&self) -> Result<Vec<MessageView>> {
        match self
            .ask(|reply| Event::Rpc(Box::new(Request::Messages), reply))
            .await?
        {
            Reply::Messages { messages, .. } => Ok(messages),
            other => anyhow::bail!("Could not read messages: {other:?}"),
        }
    }

    pub(super) async fn last_runs(&self) -> BTreeMap<Uuid, LastRunView> {
        self.schedule_runs
            .lock()
            .await
            .iter()
            .filter_map(|(id, state)| {
                state.last_run.as_ref().map(|run| {
                    (
                        *id,
                        LastRunView {
                            at: run.at,
                            summary: runs::summary(run),
                        },
                    )
                })
            })
            .collect()
    }

    /// Whether this schedule's previous post to `member` is still unread.
    async fn still_unread(
        &self,
        previous: &RunPost,
        local: bool,
        messages: &[MessageView],
    ) -> bool {
        let Some(view) = messages
            .iter()
            .find(|m| m.message_id == previous.message_id)
        else {
            return false;
        };
        match runs::unread(&view.delivery, &view.recipient.provider, local) {
            Unread::Yes => true,
            Unread::No => false,
            Unread::IfInCodexQueue => {
                match crate::codex_queue::waiting(&self.codex_home, &view.recipient.id).await {
                    Ok(items) => items
                        .iter()
                        .any(|item| item.message_id == Some(previous.message_id)),
                    Err(e) => {
                        eprintln!("Cannot read Codex's queue; posting anyway: {e:#}");
                        false
                    }
                }
            }
        }
    }

    /// Runs a schedule: posts to each recipient whose previous post from this
    /// schedule was taken, skips and reports the others.
    pub(super) async fn run_schedule(&self, id: Uuid) -> Result<Reply> {
        let schedule = self
            .schedules
            .lock()
            .await
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .with_context(|| format!("No schedule {id}; it was deleted on the admin page"))?;
        let target = match schedule.to.as_deref() {
            None => Target::Mentions,
            Some(to) if to.eq_ignore_ascii_case("channel") => Target::Channel,
            Some(name) => Target::Session(name.to_owned()),
        };
        let reached = self
            .recipients(&schedule.project, &schedule.message, &target, &[])
            .await?;
        let state = self
            .schedule_runs
            .lock()
            .await
            .get(&id)
            .cloned()
            .unwrap_or_default();
        let messages = self.recent_messages().await?;
        // Sessions on paired laptops, read only when a previous post needs checking.
        let remote: Vec<String> = if reached
            .iter()
            .any(|m| state.posts.contains_key(&m.session_id))
        {
            match self.list(None, Some(schedule.project.clone())).await? {
                Reply::Sessions { sessions, .. } => sessions
                    .into_iter()
                    .filter(|s| s.host.is_some())
                    .map(|s| s.session_id)
                    .collect(),
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let at = now()?;
        let (mut send, mut skipped) = (Vec::new(), Vec::new());
        for member in reached {
            let local = !remote.contains(&member.session_id);
            match state.posts.get(&member.session_id) {
                Some(previous) if self.still_unread(previous, local, &messages).await => {
                    skipped.push(runs::skip_line(&member.name, previous.at, at));
                }
                _ => send.push(member),
            }
        }
        let message = if schedule.team_report && !send.is_empty() {
            self.with_team(&schedule.project, &schedule.message, &messages)
                .await?
        } else {
            schedule.message.clone()
        };
        let (receipts, failed) = if send.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            self.send_post(&schedule.project, &message, &send, true, &[])
                .await?
        };
        let mut next = state;
        for receipt in &receipts {
            next.posts.insert(
                receipt.recipient.to_string(),
                RunPost {
                    message_id: receipt.message_id,
                    at,
                },
            );
        }
        next.last_run = Some(ScheduleRun {
            at,
            posted: send
                .iter()
                .filter(|m| {
                    receipts
                        .iter()
                        .any(|r| r.recipient.to_string() == m.session_id)
                })
                .map(|m| m.name.clone())
                .collect(),
            skipped: skipped.clone(),
            failed: failed.clone(),
        });
        {
            let mut all = self.schedule_runs.lock().await;
            all.insert(id, next);
            store::write_json(&self.schedule_runs_file, &*all)?;
        }
        Ok(Reply::Posted {
            project: schedule.project,
            receipts,
            failed,
            skipped,
        })
    }

    /// A direct message from the user with the team table of the session's project.
    pub(super) async fn send_with_team(
        &self,
        session_id: String,
        message: String,
        channel: Option<String>,
        scheduled: bool,
        attached: Vec<crate::attachments::Attached>,
    ) -> Result<Reply> {
        domain::validate_message(&message)?;
        let Reply::Sessions { sessions, .. } = self.list(None, None).await? else {
            anyhow::bail!("Could not list the sessions");
        };
        let project = sessions
            .iter()
            .find(|s| s.session_id == session_id)
            .map(|s| s.project.clone())
            .context("That session is not live; the team table needs its project")?;
        let messages = self.recent_messages().await?;
        let message = self.with_team(&project, &message, &messages).await?;
        let request = Request::UserSend {
            session_id,
            message,
            channel,
            scheduled,
            team_report: false,
            attachments: Vec::new(),
            attached,
            post: None,
        };
        self.ask(|reply| Event::Rpc(Box::new(request), reply)).await
    }

    /// `message` with the team table of #`project`, for a post the user writes now.
    pub(super) async fn with_team_now(&self, project: &str, message: &str) -> Result<String> {
        domain::validate_message(message)?;
        let messages = self.recent_messages().await?;
        self.with_team(project, message, &messages).await
    }

    /// `message` with the table of #`project`'s sessions at this moment.
    async fn with_team(
        &self,
        project: &str,
        message: &str,
        messages: &[MessageView],
    ) -> Result<String> {
        let Reply::Sessions { sessions, .. } = self.list(None, Some(project.to_owned())).await?
        else {
            anyhow::bail!("Could not list the sessions of #{project}");
        };
        let sessions: Vec<&Session> = sessions
            .iter()
            .filter(|s| s.agent != domain::Provider::User)
            .collect();
        let local: Vec<(String, u32)> = sessions
            .iter()
            .filter(|s| s.host.is_none() && s.pid > 0)
            .map(|s| (s.session_id.clone(), s.pid))
            .collect();
        let usage: BTreeMap<String, String> = match self.usage.processes().await {
            Ok(table) => usage::session_usage(&local, &table)
                .into_iter()
                .map(|v| (v.session_id, v.summary))
                .collect(),
            Err(e) => {
                eprintln!("Team table without usage: {e:#}");
                BTreeMap::new()
            }
        };
        let members: Vec<Member> = self
            .members(&sessions.iter().map(|s| (*s).clone()).collect::<Vec<_>>())
            .await;
        let mut rows: Vec<TeamRow> = sessions
            .iter()
            .map(|s| TeamRow {
                name: s.name.clone(),
                role: members
                    .iter()
                    .find(|m| m.session_id == s.session_id)
                    .and_then(|m| m.role.clone()),
                agent: agent_name(&s.agent).to_owned(),
                host: s.host.clone().unwrap_or_else(|| "this laptop".into()),
                status: s.status.clone(),
                usage: usage.get(&s.session_id).cloned(),
                last: last_message(&s.session_id, messages),
                waiting_for: s.waiting_for.clone(),
                working_on: None,
            })
            .collect();
        let now = now()?;
        // The user's template when it is valid (REQ-031 A-1), read at each
        // kickoff so an edit applies without a restart; else the built-in layout.
        let path = self.data.join(TEMPLATE);
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(e) => {
                let reason = if e.kind() == std::io::ErrorKind::NotFound {
                    "it is missing".to_owned()
                } else {
                    format!("it cannot be read: {e}")
                };
                report_template(&path, None, &reason);
                return Ok(team::attach(message, project, &rows, now, MESSAGE_LIMIT));
            }
        };
        let template = match team::template::parse(&bytes) {
            Ok(template) => template,
            Err(e) => {
                report_template(&path, Some(&bytes), &e.to_string());
                return Ok(team::attach(message, project, &rows, now, MESSAGE_LIMIT));
            }
        };
        let folders: Vec<PathBuf> = sessions
            .iter()
            .filter(|s| s.host.is_none() && !s.cwd.as_os_str().is_empty())
            .map(|s| s.cwd.clone())
            .collect();
        let owned = self.working_on(&folders).await;
        for row in &mut rows {
            row.working_on = owned.get(&row.name).cloned();
        }
        let short = crate::spawn::short_name(project, &*self.spawn_settings.lock().await);
        let names = team::template::Names {
            project,
            short: &short,
        };
        match team::template::render(&template, message, names, &rows, now, MESSAGE_LIMIT) {
            Ok(text) => Ok(text),
            Err(e) => {
                report_template(&path, Some(&bytes), &e.to_string());
                Ok(team::attach(message, project, &rows, now, MESSAGE_LIMIT))
            }
        }
    }

    /// The first open issue each owner holds, in board order, `#N <title>`,
    /// from the issue stores of `folders` (REQ-043, A-1 D-3); the first
    /// folder that names an owner wins. A store that cannot be read is
    /// logged and skipped: the kickoff is sent either way.
    async fn working_on(&self, folders: &[PathBuf]) -> BTreeMap<String, String> {
        let mut owned = BTreeMap::new();
        let mut seen = Vec::new();
        for folder in folders {
            if seen.contains(folder) {
                continue;
            }
            seen.push(folder.clone());
            let read = self
                .with_store(folder, false, |store| {
                    let workflow = store.workflow().map_err(|e| anyhow::anyhow!("{e}"))?;
                    let all = store.all().map_err(|e| anyhow::anyhow!("{e}"))?;
                    Ok(crate::issues::board::list(
                        &workflow,
                        &all,
                        &crate::issues::board::Filter::default(),
                    )
                    .into_iter()
                    .filter_map(|(issue, _)| {
                        issue
                            .owner
                            .clone()
                            .map(|o| (o, format!("#{} {}", issue.number, issue.title)))
                    })
                    .collect::<Vec<_>>())
                })
                .await;
            match read {
                Ok(Some(list)) => {
                    for (owner, issue) in list {
                        owned.entry(owner).or_insert(issue);
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!(
                    "Team snapshot without issues of {}: {e:#}",
                    folder.display()
                ),
            }
        }
        owned
    }
}

fn agent_name(agent: &domain::Provider) -> &'static str {
    match agent {
        domain::Provider::Codex => "codex",
        domain::Provider::Claude => "claude",
        domain::Provider::User => "user",
    }
}

/// When `session` last sent or received a message (`messages` is newest first).
fn last_message(session: &str, messages: &[MessageView]) -> Option<LastMessage> {
    let is = |id: &SessionId| id.to_string() == session;
    messages
        .iter()
        .find(|m| is(&m.sender) || is(&m.recipient))
        .map(|m| LastMessage {
            at: m.created_at,
            sent: is(&m.sender),
        })
}
