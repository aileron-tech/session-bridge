use crate::{
    attachments::{Attached, Client, store::Attachments},
    discovery::{self, Session, Sources},
    domain::{self, Delivery, Provider, SessionId},
    lan::{
        model::{ForwardOutcome, PairedPeer, apply_remote_status, complete_forward},
        service::{Inbound, Lan, PairStep},
        wire::{ForwardedMessage, PeerReply, RemoteSender},
    },
    mentions::{self, Member},
    platform,
    protocol::{ChannelSettings, MessageView, RemoteView, Reply, Request, RoleFile, ScheduleView},
    remote::{self, Remote, tunnel::Tunnels},
    roles::{self, Role, RoleBook},
    schedule::{self, Schedule},
    spawn::{
        SessionNames, SpawnSettings, Terminal,
        service::{self, Spawner},
    },
    store::{self, Envelope, Route, Store},
    transport::{self, PeerFrame},
    usage::sampler::Sampler,
};
use anyhow::{Context, Result};
use fs2::FileExt;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::{Mutex as AsyncMutex, mpsc, oneshot, watch},
    task::JoinSet,
};
use uuid::Uuid;

mod attachments;
mod channel;
mod delivery;
mod editing;
mod headroom;
mod issues;
mod kickoff;
mod requirements;
mod restart;
mod spawning;
mod trace;
mod usage;
mod waiting;
mod wake;

#[derive(Debug, Clone)]
pub struct Config {
    /// Runtime: the control socket, lock and logs.
    pub state: PathBuf,
    /// Config files and the message history (REQ-039): `~/.session-bridge`,
    /// or the state folder of a bridge run from a shell (REQ-021).
    pub data: PathBuf,
    /// The user's home: its filesystem is the disk the usage shows (REQ-029).
    pub home: PathBuf,
    pub sources: Sources,
    pub codex: PathBuf,
    /// Desktop notifications for pairing requests.
    pub notify: bool,
    /// The installed service (LaunchAgent, logon task) owns this state
    /// directory, so clients may ask it to start. False for a bridge run from
    /// a shell on its own state directory (REQ-021).
    pub supervised: bool,
    /// Show the macOS menu-bar icon while the bridge runs (REQ-022).
    pub tray: bool,
    /// Where the latest release is described (REQ-023).
    pub releases: String,
    /// An explicit URL returns one release object, even when it equals the default URL.
    pub releases_override: bool,
    /// The crontab program (REQ-025); tests use a stand-in.
    pub crontab: String,
    /// The ssh program for remote hosts (REQ-027); tests use a stand-in.
    pub ssh: String,
    /// A program that stands in for the terminal window of a started
    /// session (REQ-028); tests use one. `None` opens a real terminal.
    pub terminal: Option<String>,
}

/// Who a channel post reaches.
enum Target {
    /// The mentions in the text, or the channel's default recipient.
    Mentions,
    Channel,
    Session(String),
}
impl Config {
    pub fn socket(&self) -> PathBuf {
        platform::control_endpoint(&self.state)
    }
}
type ListResult = Result<(Reply, Option<String>)>;
enum Event {
    /// Generated inside the delivery owner; no serialized request exposes this origin.
    PipelineNotification {
        project: PathBuf,
        target: String,
        message: String,
        reply: oneshot::Sender<Reply>,
    },
    Rpc(Box<Request>, oneshot::Sender<Reply>),
    Peer(Route, Box<PeerFrame>),
    /// Local listing and the project scope it resolved.
    List {
        sender: Option<String>,
        project: Option<String>,
        reply: oneshot::Sender<ListResult>,
    },
    /// Validate a local caller and return the same live snapshot for control operations.
    CallerSessions {
        sender: Option<String>,
        reply: oneshot::Sender<ListResult>,
    },
    RemoteSeen(Vec<Session>),
    /// Sessions found by the background discovery (it runs outside the
    /// loop, so a slow `lsof` never holds messages up), per agent.
    Discovered {
        round: discovery::Round,
        generation: u64,
    },
    /// Leave the event loop and stop cleanly.
    Shutdown,
    Forwarded {
        id: Uuid,
        outcome: ForwardOutcome,
    },
    /// The posts Codex queued and has not run yet, over every message (REQ-015).
    QueuedCodexPosts(oneshot::Sender<Vec<wake::QueuedPost>>),
    /// What became of queued Codex messages (REQ-032): taken into the
    /// session (`delivered`), or dropped by the bridge (`refused`). Applied
    /// only to messages still `queued`.
    /// Each names the queued item it is about; it applies only while that
    /// item is still the message's own (REQ-046: an edit queues a new one).
    CodexOutcomes(Vec<(Uuid, Option<String>, Delivery)>),
    CodexReceipt {
        message: Uuid,
        client: Uuid,
        thread: Uuid,
        queued_item: Option<String>,
        receipt: crate::store::CodexReceipt,
        reply: oneshot::Sender<bool>,
    },
    /// Reserve a queue item for handover cleanup after validating its current owner.
    CodexCleanup {
        message: Uuid,
        thread: Uuid,
        item: String,
        client: Option<Uuid>,
        reply: oneshot::Sender<bool>,
    },
    /// A waiting message is being taken out of Codex's queue to be removed
    /// (REQ-035, #69), or no longer: meanwhile a sweep that finds its item
    /// gone must not read that as delivered.
    Removing {
        message_id: Uuid,
        on: bool,
    },
    /// A session is being restarted until `until` (Unix seconds), or no
    /// longer (`None`) (REQ-049).
    Restarting {
        session_id: String,
        name: String,
        /// The process being ended.
        pid: u32,
        until: Option<u64>,
    },
    /// The bridge closed the session (#82 B-5): it leaves the live set at
    /// once, so delivery, wake and steer treat it as ended.
    Closed {
        session_id: String,
    },
    /// An edit of the user's messages (REQ-046), in one or two passes.
    Edit {
        op: crate::edit::Op,
        items: Vec<crate::protocol::EditItem>,
        text: Option<String>,
        codex: Option<editing::CodexDone>,
        reply: oneshot::Sender<Result<editing::Answer>>,
    },
    /// What the live local Codex threads wait for from their user, by
    /// thread, from the last queue sweep (REQ-042); threads not listed do
    /// not wait or cannot be told.
    CodexWaiting(BTreeMap<Uuid, String>),
}

const DISCOVERY_PENDING_LIMIT: usize = 128;
const DISCOVERY_DEADLINE: Duration = Duration::from_secs(8);

struct PendingDiscovery {
    event: Event,
    generation: u64,
    deadline: Option<tokio::time::Instant>,
}

impl Event {
    /// Only valid requests that need an unknown identity wait for discovery.
    fn needs_discovery(&self, bridge: &Bridge) -> bool {
        let unknown = |id: &str| !bridge.known.contains_key(id);
        let native = |id: &str| {
            SessionId::parse(id)
                .is_ok_and(|session| matches!(session.provider, Provider::Codex | Provider::Claude))
        };
        match self {
            Self::Rpc(request, _) => match request.as_ref() {
                Request::Send {
                    sender,
                    session_id,
                    message,
                    project,
                } => {
                    let sender = SessionId::parse(sender);
                    let recipient = SessionId::parse(session_id);
                    domain::validate_message(message).is_ok()
                        && project
                            .as_ref()
                            .is_none_or(|p| domain::validate_project(p).is_ok())
                        && sender
                            .as_ref()
                            .is_ok_and(|s| matches!(s.provider, Provider::Codex | Provider::Claude))
                        && recipient.as_ref().is_ok_and(|recipient| {
                            sender.as_ref().is_ok_and(|sender| {
                                unknown(&sender.to_string()) || unknown(&recipient.to_string())
                            })
                        })
                }
                Request::UserSend {
                    session_id,
                    message,
                    attached,
                    ..
                } => {
                    domain::validate_message(&crate::attachments::delivered_text(message, attached))
                        .is_ok()
                        && SessionId::parse(session_id)
                            .is_ok_and(|s| matches!(s.provider, Provider::Codex | Provider::Claude))
                        && unknown(session_id)
                }
                Request::List {
                    sender: Some(sender),
                    ..
                } => native(sender) && unknown(sender),
                _ => false,
            },
            Self::List {
                sender: Some(sender),
                ..
            } => native(sender) && unknown(sender),
            Self::CallerSessions {
                sender: Some(sender),
                ..
            } => {
                native(sender)
                    && !bridge
                        .live
                        .iter()
                        .any(|session| &session.session_id == sender)
            }
            Self::Peer(_, frame) => frame
                .from
                .as_deref()
                .and_then(|v| v.strip_prefix("uds:"))
                .is_some_and(|path| {
                    !bridge
                        .live
                        .iter()
                        .any(|session| session.socket.as_deref() == Some(Path::new(path)))
                }),
            _ => false,
        }
    }

    fn disconnected(&self) -> bool {
        match self {
            Self::Rpc(_, reply) => reply.is_closed(),
            Self::List { reply, .. } | Self::CallerSessions { reply, .. } => reply.is_closed(),
            _ => false,
        }
    }

    fn refuse_discovery(self, reason: &str) {
        match self {
            Self::Rpc(_, reply) => {
                if reply
                    .send(Reply::Error {
                        message: reason.into(),
                    })
                    .is_err()
                {
                    eprintln!("Client disconnected before discovery refusal");
                }
            }
            Self::List { reply, .. } | Self::CallerSessions { reply, .. } => {
                if reply.send(Err(anyhow::anyhow!("{reason}"))).is_err() {
                    eprintln!("Client disconnected before discovery refusal");
                }
            }
            Self::Peer(_, _) => eprintln!("Rejected peer message: {reason}"),
            _ => eprintln!("Cannot defer event: {reason}"),
        }
    }
}

/// Revalidate the snapshot before a receipt can authorize a transition.
fn receipt_attempt_matches(
    attempt: &crate::store::CodexAttempt,
    thread: Uuid,
    client: Uuid,
    expected_item: Option<&str>,
    current_item: Option<&str>,
) -> bool {
    attempt.tracked
        && attempt.thread == thread
        && attempt.client_id == client
        && expected_item == current_item
}

/// A cleanup snapshot is bound to the current native submission attempt.
fn cleanup_attempt_matches(
    attempt: Option<&crate::store::CodexAttempt>,
    thread: Uuid,
    client: Option<Uuid>,
) -> bool {
    match (attempt, client) {
        (Some(attempt), Some(client)) => attempt.thread == thread && attempt.client_id == client,
        (None, None) => true,
        _ => false,
    }
}

/// Entry point for control requests from the CLI, MCP adapters and the admin
/// page: LAN setup runs here, message work goes to the daemon's event loop.
#[derive(Clone)]
pub struct Control {
    events: mpsc::Sender<Event>,
    lan: Lan,
    admin: Arc<AsyncMutex<Option<crate::admin::Admin>>>,
    /// Channel settings, saved in `channels.json` (REQ-024).
    channels: Arc<AsyncMutex<BTreeMap<String, ChannelSettings>>>,
    channels_file: PathBuf,
    /// Scheduled posts, saved in `schedules.json` and run by cron (REQ-025).
    schedules: Arc<AsyncMutex<Vec<Schedule>>>,
    schedules_file: PathBuf,
    /// Each schedule's last run and last post per session (REQ-025).
    schedule_runs: Arc<AsyncMutex<BTreeMap<Uuid, schedule::runs::ScheduleState>>>,
    schedule_runs_file: PathBuf,
    /// Codex queue items handed to a running turn (REQ-015), across restarts.
    steered_file: PathBuf,
    /// Roles and their assignments (REQ-026): the roles from the roles
    /// folder (REQ-037), the assignments saved in `roles.json`.
    roles: Arc<AsyncMutex<RoleBook>>,
    roles_file: PathBuf,
    role_folder: crate::role_files::RoleFolder,
    crontab: String,
    /// The command cron runs: this executable, and a separate state directory.
    cron_command: String,
    /// Remote hosts reached over SSH, saved in `remotes.json` (REQ-027).
    remotes: Arc<AsyncMutex<Vec<Remote>>>,
    remotes_file: PathBuf,
    tunnels: Tunnels,
    /// Short project names and the terminal, saved in `spawn.json` (REQ-028).
    spawn_settings: Arc<AsyncMutex<SpawnSettings>>,
    spawn_file: PathBuf,
    /// Terminal windows opened and not yet claimed, by launch token.
    pending: Arc<AsyncMutex<BTreeMap<Uuid, spawning::Pending>>>,
    /// Names of started sessions, shared with the event loop.
    names: Arc<std::sync::Mutex<SessionNames>>,
    /// What each session the bridge started was started with (REQ-049),
    /// saved in `launches.json`.
    launches: Arc<std::sync::Mutex<crate::spawn::launch::Launches>>,
    /// The spawn service for the terminal the user chose (REQ-028).
    spawners: Arc<dyn Fn(Terminal) -> Result<Box<dyn Spawner>> + Send + Sync>,
    /// The state directory a launch names: set for a bridge run on its own.
    launch_state: Option<PathBuf>,
    /// The bridge's home and the system temp folders: a remembered project
    /// under a temp folder outside the home is scratch (REQ-038).
    homes: Vec<PathBuf>,
    scratch_roots: Vec<PathBuf>,
    /// The user's address on this laptop (REQ-019): decisions of started
    /// sessions go to it when the user chose no master (REQ-034).
    user: SessionId,
    /// Codex's home, whose queue shows what waits for a Codex thread (REQ-032).
    codex_home: PathBuf,
    /// The Codex program sessions are started with; a session's own client
    /// is recognised by it (#82).
    codex: PathBuf,
    /// Reads host and process usage (REQ-029), shared with the LAN service.
    usage: Sampler,
    /// The last discovered local sessions, published by the event loop.
    live: watch::Receiver<Vec<Session>>,
    /// Directories of every local session the bridge has known (REQ-038).
    remembered: watch::Receiver<BTreeSet<PathBuf>>,
    /// Folders of the projects the user starred, saved in `stars.json` (REQ-040).
    stars: Arc<AsyncMutex<BTreeSet<PathBuf>>>,
    stars_file: PathBuf,
    /// Each project's issue store, opened on its first issue call (REQ-043);
    /// one that failed to open stays refused with its error until restart.
    issues: Arc<AsyncMutex<BTreeMap<PathBuf, issues::Slot>>>,
    /// Each project's requirement store, opened on its first call (REQ-044).
    requirements: Arc<AsyncMutex<BTreeMap<PathBuf, requirements::Slot>>>,
    /// Each project's requirements trace, refreshed off the loop (REQ-044).
    traces: trace::Slots,
    /// The data folder, which holds the projects' id folders (REQ-043).
    data: PathBuf,
    /// Phone access and paired phones (REQ-036).
    phone: crate::phone::service::PhoneService,
    /// The user's images (REQ-051).
    attachments: Attachments,
}
impl Control {
    /// A request from the control socket from the process `peer` (its peer
    /// credentials, where the system gives them).
    pub async fn call_from(&self, peer: Option<u32>, request: Request) -> Reply {
        if let Request::ClaimSpawn { token, pid } = &request
            && let Err(e) = self.verify_claimant(peer, *token, *pid).await
        {
            return Reply::Error {
                message: format!("{e:#}"),
            };
        }
        self.call(request).await
    }
    /// A request from the control socket (CLI, MCP adapters): it cannot write as the user.
    pub async fn call(&self, request: Request) -> Reply {
        if matches!(
            request,
            Request::Issues { .. }
                | Request::Issue { .. }
                | Request::IssueRows { .. }
                | Request::UserMoveIssue { .. }
                | Request::UserCreateRelease { .. }
        ) {
            return Reply::Error {
                message: "Only the admin page reads the board and moves cards as the user".into(),
            };
        }
        if matches!(
            request,
            Request::Workflow { .. }
                | Request::WorkflowCheck { .. }
                | Request::UserSaveWorkflow { .. }
                | Request::UserUpdatePlaybook { .. }
        ) {
            return Reply::Error {
                message: "Only the admin page reads, checks and saves a workflow".into(),
            };
        }
        if matches!(request, Request::UserSetProjectGoal { .. }) {
            return Reply::Error {
                message: "Only the user sets a project goal, on the admin page".into(),
            };
        }
        if matches!(
            request,
            Request::UserSend { .. }
                | Request::ChannelSend { .. }
                | Request::ChannelDefault { .. }
                | Request::SaveSchedule { .. }
                | Request::DeleteSchedule { .. }
                | Request::SaveRole { .. }
                | Request::DeleteRole { .. }
                | Request::AssignRole { .. }
                | Request::OpenRolesFolder
                | Request::SaveSpawnSettings { .. }
                | Request::SaveRoleDefaults { .. }
                | Request::SpawnPreview { .. }
                | Request::ProjectMaster { .. }
                | Request::ProjectStar { .. }
                | Request::RemoveWaiting { .. }
                | Request::EditMessages { .. }
                | Request::RestartPreview { .. }
                | Request::UserRestart { .. }
                | Request::ImportAliases
                | Request::Phones
                | Request::PhoneAccess { .. }
                | Request::PhoneOffer
                | Request::PhoneConfirm { .. }
                | Request::PhoneUnpair { .. }
                | Request::PhoneMode { .. }
                | Request::PhoneSendAsUser { .. }
                | Request::Requirements { .. }
                | Request::Requirement { .. }
                | Request::TraceSummary { .. }
                | Request::UserSaveRequirement { .. }
                | Request::ChannelPage { .. }
                | Request::SessionPage { .. }
        ) {
            return Reply::Error {
                message: "Only the admin page sends messages as the user".into(),
            };
        }
        // Images are the user's (REQ-051 U-4).
        if matches!(
            request,
            Request::AttachmentBegin { .. }
                | Request::AttachmentChunk { .. }
                | Request::AttachmentFinish { .. }
                | Request::AttachmentCancel { .. }
                | Request::AttachmentThumb { .. }
                | Request::AttachmentRead { .. }
                | Request::AttachmentsUsage
                | Request::AttachmentsDeleteAll
        ) {
            return Reply::Error {
                message: "Only the admin page or an allowed phone uploads and reads images".into(),
            };
        }
        self.reply(request, false, None).await
    }
    /// The phone profile for the admin page's AirDrop download, while phone
    /// access is on (REQ-036); the admin page checked its token.
    pub fn phone_profile(&self) -> Option<String> {
        self.phone.profile()
    }
    /// A request from the admin page, which checked its token and allowlist.
    /// The page starts and closes sessions as the user, never as a session.
    pub async fn call_admin(&self, request: Request) -> Reply {
        if matches!(
            request,
            Request::Spawn {
                sender: Some(_),
                ..
            } | Request::Close {
                sender: Some(_),
                ..
            }
        ) {
            return Reply::Error {
                message: "The admin page starts and closes sessions as the user".into(),
            };
        }
        self.reply(request, true, Some(Client::Admin)).await
    }
    /// A request from the paired phone `device` (REQ-036), which the phone
    /// listener authenticated: the user's words, through the phone
    /// allowlist only.
    pub async fn call_phone(&self, device: Uuid, request: Request) -> Reply {
        if !crate::phone::allow::phone_allowed(&request) {
            return Reply::Error {
                message: "Not available from the phone".into(),
            };
        }
        // Not the admin page: settings that apply to the user's own page
        // requests (REQ-034) never apply to the phone.
        self.reply(request, false, Some(Client::Phone(device)))
            .await
    }
    /// `from_page`: the request came through the admin page (the user's
    /// settings and words apply), not the control socket. `client`: the
    /// admin page or a phone, which may upload and attach images (REQ-051).
    async fn reply(&self, request: Request, from_page: bool, client: Option<Client>) -> Reply {
        self.answer(request, from_page, client)
            .await
            .unwrap_or_else(|e| match e.downcast_ref::<roles::RoleError>() {
                Some(stale @ (roles::RoleError::Changed(_) | roles::RoleError::Unversioned(_))) => {
                    Reply::Conflict {
                        message: stale.to_string(),
                    }
                }
                _ => Reply::Error {
                    message: format!("{e:#}"),
                },
            })
    }
    /// A send with images claims them for its client first, and gives
    /// them back when nothing was sent (REQ-051 S-1).
    async fn answer(
        &self,
        request: Request,
        from_page: bool,
        client: Option<Client>,
    ) -> Result<Reply> {
        let ids = match &request {
            Request::UserSend { attachments, .. } | Request::ChannelSend { attachments, .. } => {
                attachments.clone()
            }
            _ => Vec::new(),
        };
        if ids.is_empty() {
            return self.answer_request(request, from_page, client).await;
        }
        let client = client.context("Only the admin page and a paired phone attach images")?;
        let claimed = self.attachments.claim(client, &ids, now()?)?;
        let request = match request {
            Request::UserSend {
                session_id,
                message,
                channel,
                scheduled,
                team_report,
                attachments,
                attached: _,
                post,
            } => Request::UserSend {
                session_id,
                message,
                channel,
                scheduled,
                team_report,
                attachments,
                attached: claimed,
                post,
            },
            Request::ChannelSend {
                project,
                message,
                team_report,
                attachments,
                attached: _,
            } => Request::ChannelSend {
                project,
                message,
                team_report,
                attachments,
                attached: claimed,
            },
            other => other,
        };
        let reply = self.answer_request(request, from_page, Some(client)).await;
        // Each saved copy bound its images (`Bridge::enqueue`); images no
        // saved message names go back to the client.
        self.attachments.release(&ids)?;
        reply
    }
    async fn answer_request(
        &self,
        request: Request,
        from_page: bool,
        client: Option<Client>,
    ) -> Result<Reply> {
        Ok(match request {
            Request::Network {
                enabled,
                port,
                name,
                local_only,
            } => {
                let lan = self
                    .lan
                    .set_network(enabled, port, name, local_only)
                    .await?;
                self.sync_tunnels().await?;
                Reply::Lan { lan }
            }
            Request::Remotes => self.remotes().await?,
            Request::AddRemote { host, port } => {
                remote::validate_host(&host)?;
                let lan = self.lan.view().await?;
                anyhow::ensure!(
                    lan.network.port.is_some(),
                    "Turn networking on first: session-bridge network on (add --local-only to stay off the local network)"
                );
                let mut remotes = self.remotes.lock().await;
                anyhow::ensure!(
                    !remotes.iter().any(|r| r.host == host),
                    "{host} is already a remote host"
                );
                let local_port = std::net::TcpListener::bind(("127.0.0.1", 0))?
                    .local_addr()?
                    .port();
                let mut next = remotes.clone();
                next.push(Remote {
                    host,
                    remote_port: port.unwrap_or(crate::lan::state::DEFAULT_PORT),
                    local_port,
                    back_port: remote::back_port(&lan.network.fingerprint),
                });
                store::write_json(&self.remotes_file, &next)?;
                *remotes = next;
                drop(remotes);
                self.sync_tunnels().await?;
                self.remotes().await?
            }
            Request::RemoveRemote { host } => {
                let mut remotes = self.remotes.lock().await;
                let next: Vec<Remote> =
                    remotes.iter().filter(|r| r.host != host).cloned().collect();
                anyhow::ensure!(next.len() < remotes.len(), "{host} is not a remote host");
                store::write_json(&self.remotes_file, &next)?;
                *remotes = next;
                drop(remotes);
                self.tunnels.remove(&host).await;
                self.remotes().await?
            }
            Request::Lan => Reply::Lan {
                lan: self.lan_view().await?,
            },
            Request::Pair { host } => {
                let through = self
                    .remotes
                    .lock()
                    .await
                    .iter()
                    .find(|r| r.host == host)
                    .cloned();
                let pairing = match through {
                    Some(remote) => {
                        let address =
                            std::net::SocketAddr::from(([127, 0, 0, 1], remote.local_port));
                        self.lan
                            .pair_through(&host, address, remote.back_port)
                            .await?
                    }
                    None => self.lan.pair(&host).await?,
                };
                Reply::Pairing {
                    id: pairing.id,
                    host: pairing.host,
                    expires_in: pairing.expires_in,
                }
            }
            Request::PairCode { id, code } => match self.lan.submit_code(id, &code).await? {
                PairStep::Paired { host, key } => Reply::Paired { host, key },
                PairStep::WrongCode { attempts_left } => Reply::WrongCode { attempts_left },
            },
            Request::Unpair { host } => Reply::Unpaired {
                host: self.lan.unpair(&host)?,
            },
            Request::Admin => {
                let mut admin = self.admin.lock().await;
                if admin.is_none() {
                    *admin = Some(crate::admin::start(self.clone())?);
                }
                Reply::Admin {
                    url: admin.as_ref().context("Admin page missing")?.url.clone(),
                }
            }
            Request::List { sender, project } => {
                let reply = self.list(sender.clone(), project).await?;
                let folder = sender.as_ref().and_then(|id| {
                    self.live
                        .borrow()
                        .iter()
                        .find(|session| &session.session_id == id)
                        .map(|session| session.cwd.clone())
                });
                let reading = match (sender, folder) {
                    (_, Some(folder)) => self.headroom_for(&folder).await,
                    (None, None) => self.home_headroom().await,
                    (Some(_), None) => {
                        self.unknown_headroom("Calling session directory unavailable")
                            .await
                    }
                };
                match reply {
                    Reply::Sessions {
                        sessions,
                        recent_messages,
                        unavailable_hosts,
                        ..
                    } => Reply::Sessions {
                        sessions,
                        recent_messages,
                        unavailable_hosts,
                        headroom: Some(reading),
                    },
                    other => other,
                }
            }
            Request::ChannelSend {
                project,
                message,
                team_report,
                attachments: _,
                attached,
            } => {
                let message = if team_report {
                    self.with_team_now(&project, &message).await?
                } else {
                    message
                };
                self.post(project, message, Target::Mentions, false, &attached)
                    .await?
            }
            request @ (Request::AttachmentBegin { .. }
            | Request::AttachmentChunk { .. }
            | Request::AttachmentFinish { .. }
            | Request::AttachmentCancel { .. }
            | Request::AttachmentThumb { .. }
            | Request::AttachmentRead { .. }
            | Request::AttachmentsUsage
            | Request::AttachmentsDeleteAll) => self.attachment_call(request, client).await?,
            Request::Schedules => self.schedules().await?,
            Request::SaveSchedule {
                id,
                cron,
                project,
                to,
                message,
                team_report,
            } => {
                let schedule = Schedule {
                    id: id.unwrap_or_else(Uuid::new_v4),
                    cron: cron.trim().to_owned(),
                    project,
                    to: to.filter(|t| !t.is_empty()),
                    message,
                    team_report,
                };
                schedule::validate(&schedule)?;
                let mut schedules = self.schedules.lock().await;
                let mut next = schedules.clone();
                match next.iter_mut().find(|s| s.id == schedule.id) {
                    Some(existing) => *existing = schedule,
                    None => next.push(schedule),
                }
                self.store_schedules(&schedules, &next).await?;
                *schedules = next;
                drop(schedules);
                self.schedules().await?
            }
            Request::DeleteSchedule { id } => {
                let mut schedules = self.schedules.lock().await;
                let next: Vec<Schedule> =
                    schedules.iter().filter(|s| s.id != id).cloned().collect();
                anyhow::ensure!(next.len() < schedules.len(), "No schedule {id}");
                self.store_schedules(&schedules, &next).await?;
                *schedules = next;
                drop(schedules);
                self.schedules().await?
            }
            Request::Roles => self.roles_reply(&*self.roles.lock().await),
            Request::OpenRolesFolder => {
                crate::role_files::open_folder(self.role_folder.dir()).await?;
                self.roles_reply(&*self.roles.lock().await)
            }
            Request::SaveRole {
                name,
                prompt,
                previous,
                version,
            } => {
                let mut book = self.roles.lock().await;
                let next = book.save(
                    Role {
                        name: name.clone(),
                        prompt,
                    },
                    previous.as_deref(),
                )?;
                let old = previous
                    .as_deref()
                    .and_then(|p| book.role(p))
                    .map(|r| r.name.clone());
                // The text the page or phone edited is still the file's: an
                // edit in another editor since then is never overwritten
                // silently. A file that exists needs the version it was read
                // at; a new role needs none.
                let read = old.as_deref().unwrap_or(&name);
                match (self.role_folder.version_on_disk(read)?, version) {
                    (None, _) => {}
                    (Some(_), None) => {
                        return Err(roles::RoleError::Unversioned(read.to_owned()).into());
                    }
                    (Some(disk), Some(version)) if disk != version => {
                        return Err(roles::RoleError::Changed(read.to_owned()).into());
                    }
                    (Some(_), Some(_)) => {}
                }
                let saved = next.role(&name).context("Role not saved")?.clone();
                match &old {
                    Some(old) => self.role_folder.rename(old, &saved)?,
                    None => self.role_folder.write(&saved)?,
                }
                store::write_json(&self.roles_file, &next)?;
                let mut next = next;
                next.files
                    .versions
                    .remove(old.as_deref().unwrap_or(&saved.name));
                next.files
                    .versions
                    .insert(saved.name.clone(), roles::version(saved.prompt.as_bytes()));
                *book = next;
                self.roles_reply(&book)
            }
            Request::SaveRoleDefaults {
                role,
                agent,
                claude_model,
                claude_effort,
                codex_model,
                codex_effort,
            } => {
                let defaults = crate::spawn::choice::RoleDefaults::parse(
                    agent,
                    (claude_model.as_deref(), claude_effort.as_deref()),
                    (codex_model.as_deref(), codex_effort.as_deref()),
                )?;
                let mut book = self.roles.lock().await;
                let next = book.set_defaults(&role, defaults)?;
                store::write_json(&self.roles_file, &next)?;
                *book = next;
                self.roles_reply(&book)
            }
            Request::DeleteRole { name } => {
                let mut book = self.roles.lock().await;
                let mut next = book.delete(&name)?;
                let gone = book.role(&name).map(|r| r.name.clone()).unwrap_or(name);
                self.role_folder.remove(&gone)?;
                store::write_json(&self.roles_file, &next)?;
                next.files.versions.remove(&gone);
                *book = next;
                self.roles_reply(&book)
            }
            Request::AssignRole { session_id, role } => {
                let Reply::Sessions { sessions, .. } = self.list(None, None).await? else {
                    anyhow::bail!("Could not list the sessions");
                };
                let session = sessions
                    .iter()
                    .find(|s| s.session_id == session_id)
                    .context("That session is not live")?;
                let (next, prompt) = {
                    let book = self.roles.lock().await;
                    let next =
                        book.assign_session(&session.session_id, &session.name, role.as_deref())?;
                    let prompt = role
                        .as_deref()
                        .and_then(|r| book.role(r))
                        .map(roles::assignment_message);
                    (next, prompt)
                };
                store::write_json(&self.roles_file, &next)?;
                *self.roles.lock().await = next.clone();
                if let Some(message) = prompt {
                    let request = Request::UserSend {
                        session_id,
                        message,
                        channel: None,
                        scheduled: false,
                        team_report: false,
                        attachments: Vec::new(),
                        attached: Vec::new(),
                        post: None,
                    };
                    if let Reply::Error { message } = self
                        .ask(|reply| Event::Rpc(Box::new(request), reply))
                        .await?
                    {
                        anyhow::bail!("Role saved, but its prompt was not sent: {message}");
                    }
                }
                self.roles_reply(&next)
            }
            Request::RunSchedule { id } => self.run_schedule(id).await?,
            Request::UserSend {
                session_id,
                message,
                channel,
                scheduled,
                team_report: true,
                attachments: _,
                attached,
                post: _,
            } => {
                self.send_with_team(session_id, message, channel, scheduled, attached)
                    .await?
            }
            Request::Channels => Reply::Channels {
                channels: self.channels.lock().await.clone(),
            },
            Request::ChannelDefault { project, name } => self.set_default(project, name).await?,
            Request::Spawn {
                sender,
                project,
                agent,
                role,
                model,
                effort,
                note,
            } => {
                let start = spawning::Start {
                    sender,
                    project,
                    agent,
                    role,
                    model,
                    effort,
                    note,
                };
                self.spawn(start, from_page).await?
            }
            Request::SpawnPreview {
                role,
                project,
                agent,
                model,
                effort,
            } => {
                self.spawn_preview(role, project, agent, model, effort)
                    .await?
            }
            Request::Close { sender, session_id } => self.close(sender, session_id).await?,
            Request::ClaimSpawn { token, pid } => self.claim(token, pid).await?,
            Request::SpawnSettings => self.spawn_settings_reply().await,
            Request::ImportAliases => self.import_aliases().await?,
            Request::Projects => self.projects().await?,
            Request::Waiting => self.waiting().await?,
            Request::RemoveWaiting {
                session_id,
                message_id,
                queued_id,
            } => {
                self.remove_waiting(session_id, message_id, queued_id)
                    .await?
            }
            Request::EditMessages { op, items, text } => {
                let reply = self.edit_messages(op, items, text).await?;
                // A deleted message's images go with it (REQ-051 S-4).
                if op == crate::edit::Op::Delete
                    && let Reply::Edited { copies } = &reply
                {
                    let deleted: Vec<Uuid> = copies
                        .iter()
                        .filter(|c| c.view.is_some())
                        .map(|c| c.message_id)
                        .collect();
                    self.attachments.deleted(&deleted, now()?)?;
                }
                reply
            }
            Request::RestartPreview {
                session_id,
                role,
                model,
                effort,
                flags,
                resend,
                prompt,
            } => {
                self.restart_preview(
                    session_id,
                    restart::Overrides {
                        role,
                        model,
                        effort,
                        flags,
                        resend,
                        prompt,
                    },
                )
                .await?
            }
            Request::UserRestart {
                session_id,
                pid,
                role,
                model,
                effort,
                flags,
                resend,
                prompt,
            } => {
                self.user_restart(restart::Restart {
                    session_id,
                    pid,
                    role,
                    model,
                    effort,
                    flags,
                    resend,
                    prompt,
                })
                .await?
            }
            Request::ProjectMaster { project, name } => self.set_master(project, name).await?,
            Request::ProjectStar { dir, starred } => self.set_star(dir, starred).await?,
            request @ (Request::CreateIssue { .. }
            | Request::UpdateIssue { .. }
            | Request::MoveIssue { .. }
            | Request::ListIssues { .. }
            | Request::ShowIssue { .. }
            | Request::Issues { .. }
            | Request::Issue { .. }
            | Request::IssueRows { .. }
            | Request::UserMoveIssue { .. }
            | Request::UserCreateRelease { .. }
            | Request::Workflow { .. }
            | Request::WorkflowCheck { .. }
            | Request::UserSaveWorkflow { .. }
            | Request::UserUpdatePlaybook { .. }
            | Request::UserSetProjectGoal { .. }) => self.issue_call(request).await?,
            request @ (Request::CreateRequirement { .. }
            | Request::UpdateRequirement { .. }
            | Request::ListRequirements { .. }
            | Request::ShowRequirement { .. }
            | Request::Requirements { .. }
            | Request::Requirement { .. }
            | Request::TraceSummary { .. }
            | Request::Trace { .. }
            | Request::TraceRequirements { .. }
            | Request::RequirementsExport { .. }
            | Request::RequirementsImport { .. }
            | Request::UserSaveRequirement { .. }) => self.requirement_call(request).await?,
            Request::Usage => self.usage().await?,
            Request::SaveSpawnSettings {
                project,
                short_name,
                terminal,
                claude,
                codex,
                headroom,
            } => {
                self.save_spawn_settings(project, short_name, terminal, claude, codex, headroom)
                    .await?
            }
            Request::Status => {
                let reply = self
                    .ask(|reply| Event::Rpc(Box::new(Request::Status), reply))
                    .await?;
                match reply {
                    Reply::Status {
                        pid,
                        sessions,
                        messages,
                        ..
                    } => Reply::Status {
                        pid,
                        sessions,
                        messages,
                        headroom: Some(self.home_headroom().await),
                    },
                    other => other,
                }
            }
            Request::Shutdown => {
                self.events.send(Event::Shutdown).await?;
                Reply::ShuttingDown {
                    pid: std::process::id(),
                }
            }
            request @ (Request::Phones
            | Request::PhoneAccess { .. }
            | Request::PhoneOffer
            | Request::PhoneConfirm { .. }
            | Request::PhoneUnpair { .. }
            | Request::PhoneMode { .. }
            | Request::PhoneSendAsUser { .. }) => {
                let label = self.lan.view().await?.network.host;
                self.phone.answer(request, self.clone(), &label).await?
            }
            other => self.ask(|reply| Event::Rpc(Box::new(other), reply)).await?,
        })
    }
    /// Sessions here and on paired laptops, in the resolved scope.
    async fn list(&self, sender: Option<String>, project: Option<String>) -> Result<Reply> {
        Ok({
            let (reply, scope) = self
                .ask(|reply| Event::List {
                    sender,
                    project,
                    reply,
                })
                .await??;
            let Reply::Sessions {
                mut sessions,
                recent_messages,
                ..
            } = reply
            else {
                return Ok(reply);
            };
            let (remote, unavailable_hosts) = self.lan.list_remote(scope).await?;
            let fresh: Vec<Session> = remote
                .into_iter()
                .filter(|r| !sessions.iter().any(|s| s.session_id == r.session_id))
                .collect();
            self.events.send(Event::RemoteSeen(fresh.clone())).await?;
            sessions.extend(fresh);
            self.mark_working(&mut sessions).await;
            // REQ-057 (N-4): the session that holds root is marked, so the
            // page offers neither Close nor Restart for it.
            let roots = self.root_holders(&sessions).await;
            for s in sessions
                .iter_mut()
                .filter(|s| roots.contains(&s.session_id))
            {
                s.restart = Some(crate::spawn::launch::root_view(&s.name));
            }
            Reply::Sessions {
                sessions,
                recent_messages,
                unavailable_hosts,
                headroom: None,
            }
        })
    }
    /// Posts in a project channel to the sessions the text mentions (REQ-020).
    /// Sets (by a live session's name) or clears a channel's default recipient.
    async fn set_default(&self, project: String, name: Option<String>) -> Result<Reply> {
        domain::validate_project(&project)?;
        anyhow::ensure!(
            !project.contains('/'),
            "A channel is a project name, not a path"
        );
        let name = match name {
            None => None,
            Some(name) => {
                let Reply::Sessions { sessions, .. } =
                    self.list(None, Some(project.clone())).await?
                else {
                    anyhow::bail!("Could not list the sessions of #{project}");
                };
                let members = self.members(&sessions).await;
                mentions::resolve(&format!("@{name}"), &members, &project, None)?;
                // A session name, or else a role (REQ-026), as spelled where it is kept.
                let session = members
                    .iter()
                    .find(|m| unicase::eq(m.name.as_str(), name.as_str()));
                Some(match session {
                    Some(member) => member.name.clone(),
                    None => members
                        .iter()
                        .filter_map(|m| m.role.as_deref())
                        .find(|role| unicase::eq(*role, name.as_str()))
                        .map(str::to_owned)
                        .context("Default recipient not found")?,
                })
            }
        };
        let mut channels = self.channels.lock().await;
        match name {
            Some(name) => {
                channels.entry(project).or_default().default_recipient = Some(name);
            }
            None => {
                if let Some(settings) = channels.get_mut(&project) {
                    settings.default_recipient = None;
                }
                channels.retain(|_, s| s != &ChannelSettings::default());
            }
        }
        store::write_json(&self.channels_file, &*channels)?;
        Ok(Reply::Channels {
            channels: channels.clone(),
        })
    }
    /// The LAN view, where a paired bridge reached through a connected SSH
    /// tunnel counts as online (mDNS never sees it).
    async fn lan_view(&self) -> Result<crate::lan::model::LanView> {
        let mut view = self.lan.view().await?;
        let Reply::Remotes { remotes } = self.remotes().await? else {
            return Ok(view);
        };
        for host in view.hosts.iter_mut().filter(|h| h.paired && !h.online) {
            host.online = host.addresses.iter().any(|address| {
                address.ip().is_loopback()
                    && remotes
                        .iter()
                        .any(|r| r.local_port == address.port() && r.state == "connected")
            });
        }
        Ok(view)
    }
    /// Runs one SSH tunnel per remote host while networking is on.
    async fn sync_tunnels(&self) -> Result<()> {
        let Some(own_port) = self.lan.view().await?.network.port else {
            self.tunnels.stop_all().await;
            return Ok(());
        };
        for remote in self.remotes.lock().await.iter() {
            self.tunnels.ensure(remote.clone(), own_port).await;
        }
        Ok(())
    }
    /// Remote hosts and the state of their tunnels.
    async fn remotes(&self) -> Result<Reply> {
        let statuses = self.tunnels.statuses().await;
        let mut views = Vec::new();
        for remote in self.remotes.lock().await.iter() {
            let reported = statuses.get(&remote.host).cloned();
            let answers = tokio::time::timeout(
                Duration::from_millis(500),
                tokio::net::TcpStream::connect(("127.0.0.1", remote.local_port)),
            )
            .await
            .is_ok_and(|c| c.is_ok());
            let state = match reported.as_deref() {
                None => "networking off".to_owned(),
                Some("running") if answers => "connected".to_owned(),
                Some("running") | Some("starting") => "connecting".to_owned(),
                Some(reason) => format!("down: {reason}"),
            };
            views.push(RemoteView {
                host: remote.host.clone(),
                remote_port: remote.remote_port,
                local_port: remote.local_port,
                back_port: remote.back_port,
                state,
            });
        }
        Ok(Reply::Remotes { remotes: views })
    }
    /// The roles, their assignments and files (REQ-026, REQ-037).
    fn roles_reply(&self, book: &RoleBook) -> Reply {
        Reply::Roles {
            roles: book.roles.clone(),
            assignments: book.assignments.clone(),
            folder: self.role_folder.dir().to_string_lossy().into_owned(),
            files: book
                .roles
                .iter()
                .map(|r| {
                    (
                        r.name.clone(),
                        RoleFile {
                            path: self
                                .role_folder
                                .path(&r.name)
                                .to_string_lossy()
                                .into_owned(),
                            // A root.md that is not loaded still has a version
                            // on disk, which a save of root must carry.
                            version: book.files.versions.get(&r.name).cloned().or_else(|| {
                                self.role_folder.version_on_disk(&r.name).ok().flatten()
                            }),
                        },
                    )
                })
                .collect(),
            not_loaded: book.files.not_loaded.clone(),
            defaults: book.defaults.clone(),
        }
    }
    /// The local sessions among `sessions` that hold root (REQ-028: by
    /// session id or launch, not by name), by id.
    pub(super) async fn root_holders(&self, sessions: &[Session]) -> BTreeSet<String> {
        let book = self.roles.lock().await;
        let names = self.names.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .iter()
            .filter(|s| s.host.is_none() && s.agent != Provider::User)
            .filter(|s| crate::spawn::holds_root(&book, &names, &s.session_id, &s.name))
            .map(|s| s.session_id.clone())
            .collect()
    }
    /// Channel members with their roles (REQ-026).
    async fn members(&self, sessions: &[Session]) -> Vec<Member> {
        let book = self.roles.lock().await;
        sessions
            .iter()
            .map(|s| Member {
                session_id: s.session_id.clone(),
                name: s.name.clone(),
                role: book.role_of(&s.name).map(str::to_owned),
            })
            .collect()
    }
    /// Rewrites this bridge's crontab lines (from `before` to `next`), then
    /// saves the schedules; a crontab failure changes nothing.
    async fn store_schedules(&self, before: &[Schedule], next: &[Schedule]) -> Result<()> {
        anyhow::ensure!(
            cfg!(unix),
            "Scheduling uses crontab, which Windows does not have"
        );
        let owned: BTreeSet<Uuid> = before.iter().chain(next).map(|s| s.id).collect();
        let table = schedule::crontab::read(&self.crontab).await?;
        schedule::crontab::write(
            &self.crontab,
            &schedule::render(&table, next, &self.cron_command, &owned),
        )
        .await?;
        store::write_json(&self.schedules_file, &next)
    }
    /// The schedules, whether cron has each, and the user's other crontab lines.
    async fn schedules(&self) -> Result<Reply> {
        let schedules = self.schedules.lock().await.clone();
        let runs = self.last_runs().await;
        if !cfg!(unix) {
            return Ok(Reply::Schedules {
                schedules: schedules
                    .into_iter()
                    .map(|schedule| ScheduleView {
                        last_run: runs.get(&schedule.id).cloned(),
                        schedule,
                        installed: false,
                    })
                    .collect(),
                other_lines: Vec::new(),
                available: false,
                problem: None,
            });
        }
        let table = match schedule::crontab::read(&self.crontab).await {
            Ok(table) => table,
            Err(e) => {
                // Still list the schedules, read-only, with the reason.
                return Ok(Reply::Schedules {
                    schedules: schedules
                        .into_iter()
                        .map(|schedule| ScheduleView {
                            last_run: runs.get(&schedule.id).cloned(),
                            schedule,
                            installed: false,
                        })
                        .collect(),
                    other_lines: Vec::new(),
                    available: true,
                    problem: Some(format!("{e:#}")),
                });
            }
        };
        let owned: BTreeSet<Uuid> = schedules.iter().map(|s| s.id).collect();
        let foreign = schedule::foreign_lines(&table, &owned);
        let lines = schedule::parse(&table);
        let installed: BTreeSet<Uuid> = lines
            .iter()
            .filter_map(|line| match line {
                schedule::Line::Managed(id) => Some(*id),
                schedule::Line::Other(_) => None,
            })
            .collect();
        Ok(Reply::Schedules {
            schedules: schedules
                .into_iter()
                .map(|schedule| ScheduleView {
                    installed: installed.contains(&schedule.id),
                    last_run: runs.get(&schedule.id).cloned(),
                    schedule,
                })
                .collect(),
            other_lines: lines
                .into_iter()
                .filter_map(|line| match line {
                    schedule::Line::Other(text) if text != schedule::HEADER => Some(text),
                    _ => None,
                })
                .chain(foreign)
                .collect(),
            available: true,
            problem: None,
        })
    }
    async fn post(
        &self,
        project: String,
        message: String,
        target: Target,
        scheduled: bool,
        images: &[Attached],
    ) -> Result<Reply> {
        let reached = self.recipients(&project, &message, &target, images).await?;
        let (receipts, failed) = self
            .send_post(&project, &message, &reached, scheduled, images)
            .await?;
        Ok(Reply::Posted {
            project,
            receipts,
            failed,
            skipped: Vec::new(),
        })
    }
    /// The live members of #`project` a post reaches. A post with images
    /// reaches no session on a paired laptop (REQ-051 S-2).
    async fn recipients(
        &self,
        project: &str,
        message: &str,
        target: &Target,
        images: &[Attached],
    ) -> Result<Vec<Member>> {
        domain::validate_message(&crate::attachments::delivered_text(message, images))?;
        domain::validate_project(project)?;
        anyhow::ensure!(
            !project.contains('/'),
            "A channel is a project name, not a path"
        );
        let Reply::Sessions { sessions, .. } = self.list(None, Some(project.to_owned())).await?
        else {
            anyhow::bail!("Could not list the sessions of #{project}");
        };
        let members = self.members(&sessions).await;
        let default = self
            .channels
            .lock()
            .await
            .get(project)
            .and_then(|c| c.default_recipient.clone());
        // Without a default, a post without a mention goes to root (#28 R-4a).
        let roots = self.root_holders(&sessions).await;
        let mut holders: Vec<&Session> = sessions
            .iter()
            .filter(|s| roots.contains(&s.session_id))
            .collect();
        holders.sort_by(|a, b| a.name.cmp(&b.name));
        let root = holders.first().map(|s| s.name.as_str());
        let reached = match target {
            Target::Mentions => mentions::resolve(
                message,
                &members,
                project,
                mentions::default_for(default.as_deref(), root),
            )?,
            Target::Channel => mentions::resolve("@channel", &members, project, None)?,
            Target::Session(name) => {
                mentions::resolve(&format!("@{name}"), &members, project, None)?
            }
        };
        if !images.is_empty()
            && let Some(host) = sessions
                .iter()
                .filter(|s| reached.contains(&s.session_id))
                .find_map(|s| s.host.clone())
        {
            return Err(crate::attachments::AttachError::Remote(host).into());
        }
        Ok(reached
            .into_iter()
            .filter_map(|id| members.iter().find(|m| m.session_id == id).cloned())
            .collect())
    }
    /// Sends a post to each member as the user in #`project`.
    async fn send_post(
        &self,
        project: &str,
        message: &str,
        members: &[Member],
        scheduled: bool,
        images: &[Attached],
    ) -> Result<(Vec<crate::protocol::Receipt>, Vec<String>)> {
        let (mut receipts, mut failed) = (Vec::new(), Vec::new());
        // Every copy of this post carries its id (#42).
        let post = Uuid::new_v4();
        for member in members {
            let request = Request::UserSend {
                session_id: member.session_id.clone(),
                message: message.to_owned(),
                channel: Some(project.to_owned()),
                scheduled,
                team_report: false,
                attachments: Vec::new(),
                attached: images.to_vec(),
                post: Some(post),
            };
            match self
                .ask(|reply| Event::Rpc(Box::new(request), reply))
                .await?
            {
                Reply::Receipt { receipt } => receipts.push(receipt),
                Reply::Error { message } => failed.push(format!("@{}: {message}", member.name)),
                other => failed.push(format!("@{}: unexpected reply {other:?}", member.name)),
            }
        }
        Ok((receipts, failed))
    }
    async fn ask<T>(&self, event: impl FnOnce(oneshot::Sender<T>) -> Event) -> Result<T> {
        let (reply, result) = oneshot::channel();
        self.events.send(event(reply)).await?;
        result.await.context("Bridge stopped before answering")
    }
}
struct Bridge {
    /// The user's images, for the views of their messages (REQ-051).
    attachments: Attachments,
    /// The channel pages' indexes (REQ-020 A-1, #42), in memory.
    channel_index: crate::channel::Index,
    config: Config,
    store: Store,
    messages: BTreeMap<Uuid, Envelope>,
    /// The order `messages` were first saved in (REQ-019).
    first_seen: store::FirstSeen,
    live: Vec<Session>,
    known: BTreeMap<String, Session>,
    bound: BTreeSet<PathBuf>,
    events: mpsc::Sender<Event>,
    peers: mpsc::Sender<(Route, Box<PeerFrame>)>,
    listeners: JoinSet<Result<()>>,
    native_peers: crate::native_peers::NativePeers,
    lan: Lan,
    live_sessions: watch::Sender<Vec<Session>>,
    remembered: watch::Sender<BTreeSet<PathBuf>>,
    /// Forwards and status reports in flight; each logs its own failure.
    tasks: JoinSet<Result<()>>,
    /// The user's address on this laptop (REQ-019).
    user: SessionId,
    /// Names of started sessions (REQ-028), shared with `Control`.
    names: Arc<std::sync::Mutex<SessionNames>>,
    /// What live local Codex threads wait for, from the last sweep (REQ-042).
    codex_waiting: BTreeMap<Uuid, String>,
    /// Copies an edit is taking out of Codex's queue (REQ-046): their
    /// leaving it is not a delivery.
    taking_from_codex: BTreeSet<Uuid>,
    /// The agents a discovery has read since the start (REQ-050, REQ-015
    /// A-1 F-2). Until an agent was read, its absent session says nothing
    /// about who ended, so no message to it is refused as sent to an ended
    /// session (REQ-038).
    discovered: discovery::Discovered,
    /// Launch records, shared with `Control` (REQ-049).
    launches: Arc<std::sync::Mutex<crate::spawn::launch::Launches>>,
    /// Sessions being restarted, by id: their name and until when (Unix
    /// seconds) they are away rather than ended (REQ-049 M-1).
    /// The process it had: until a new one is listed, it is not back.
    restarting: BTreeMap<String, (String, u64, u32)>,
    /// Restarts that did not come back within their window, by id: the
    /// name and when the window ended; listed for a while (REQ-049 M-2).
    restart_failed: BTreeMap<String, (String, u64)>,
    /// Of those, the Codex sessions of the app server: away, out of the
    /// live set while their thread stays loaded without a window (#82).
    away_after_restart: BTreeSet<String>,
}
/// How long a starting daemon retries its lock (REQ-050): a client's check
/// of the lock holds it for a moment, which must not stop the start it is
/// waiting for. A second daemon beside a running one still fails, after
/// this long.
const LOCK_RETRY: Duration = Duration::from_secs(1);

/// Takes the single-instance lock (REQ-021), retrying a held lock every
/// 50 ms for up to [`LOCK_RETRY`].
async fn take_lock(lock: &std::fs::File) -> std::io::Result<()> {
    let deadline = tokio::time::Instant::now() + LOCK_RETRY;
    loop {
        match lock.try_lock_exclusive() {
            Err(e)
                if e.kind() == fs2::lock_contended_error().kind()
                    && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            taken => return taken,
        }
    }
}
pub async fn run(config: Config) -> Result<()> {
    store::ensure_private_dir(&config.state)?;
    let lock = platform::private_options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(config.state.join("daemon.lock"))?;
    take_lock(&lock)
        .await
        .context("Another session-bridge daemon is running")?;
    // The installed bridge's first start in its data folder (REQ-039).
    if config.supervised {
        match crate::migrate::prepare(&config.state, &config.data)? {
            crate::migrate::Outcome::Copied { files } => eprintln!(
                "Started {}: copied {files} config files from {}; the message history starts empty",
                config.data.display(),
                config.state.display()
            ),
            crate::migrate::Outcome::Fresh => {
                eprintln!("Started {} empty", config.data.display())
            }
            crate::migrate::Outcome::Present => {}
        }
    }
    let store = Store::open(config.data.clone())?;
    // Under the lock and before any save (REQ-039).
    match store.tidy_history()? {
        store::Tidied::Nothing => {}
        store::Tidied::Repaired(store::Repair {
            torn: Some(line), ..
        }) => eprintln!("Cut off the torn last line {line} of {}", store::HISTORY),
        store::Tidied::Repaired(_) => {
            eprintln!("Ended the last line of {}", store::HISTORY)
        }
        store::Tidied::Compacted {
            lines,
            messages,
            torn,
        } => eprintln!(
            "Compacted {}: {lines} lines to {messages}{}",
            store::HISTORY,
            torn.map_or_else(String::new, |line| format!(
                ", dropped the torn last line {line}"
            ))
        ),
    }
    let socket = config.socket();
    let (events, mut receiver) = mpsc::channel(DISCOVERY_PENDING_LIMIT);
    let (peers, mut peer_receiver) = mpsc::channel(DISCOVERY_PENDING_LIMIT);
    let (discover_now, mut discovery_requests) = watch::channel(0_u64);
    let mut discovery_generation = 0_u64;
    let mut pending = VecDeque::<PendingDiscovery>::new();
    let mut ready = VecDeque::<PendingDiscovery>::new();
    let mut pending_tick = tokio::time::interval(Duration::from_millis(100));
    let (inbound, mut inbound_receiver) = mpsc::channel(64);
    let (live_sessions, live) = watch::channel(Vec::new());
    let (remembered_dirs, remembered) = watch::channel(BTreeSet::new());
    let usage = Sampler::new(config.home.clone())?;
    let lan = Lan::open(
        &config.data,
        config.notify,
        inbound,
        live.clone(),
        usage.clone(),
    )?;
    if let Err(e) = lan.start_saved().await {
        eprintln!("Networking did not start; local messaging continues: {e:#}");
    }
    // An unreadable launches.json never blocks the bridge: restarts are
    // then not offered (REQ-049).
    let launches = Arc::new(std::sync::Mutex::new(
        if config.data.join(LAUNCHES).exists() {
            store::read_json::<crate::spawn::launch::Launches>(&config.data.join(LAUNCHES))
                .map(|l| l.pruned(now().unwrap_or(0)))
                .unwrap_or_else(|e| {
                    eprintln!("Unreadable {LAUNCHES}; restarts are not offered: {e:#}");
                    crate::spawn::launch::Launches::default()
                })
        } else {
            crate::spawn::launch::Launches::default()
        },
    ));
    let names = Arc::new(std::sync::Mutex::new(
        if config.data.join("names.json").exists() {
            store::read_json(&config.data.join("names.json"))?
        } else {
            SessionNames::default()
        },
    ));
    let spawn_settings = crate::spawn::load_settings(
        if config.data.join("spawn.json").exists() {
            Some(store::read_json(&config.data.join("spawn.json"))?)
        } else {
            None
        },
        service::agterm_installed(&config.home),
        service::iterm_installed(&config.home),
    )?;
    let user = store.user()?;
    // Roles (REQ-037): files in the roles folder, read now and watched.
    let role_folder = crate::role_files::RoleFolder::open(config.data.join("roles"))?;
    let mut book = if config.data.join("roles.json").exists() {
        store::read_json::<RoleBook>(&config.data.join("roles.json"))?
    } else {
        RoleBook::default()
    };
    let (scan, reads, migrated) = crate::role_files::load(&role_folder, &mut book)?;
    if migrated {
        store::write_json(&config.data.join("roles.json"), &book)?;
    }
    let roles = Arc::new(AsyncMutex::new(book));
    crate::role_files::watch(role_folder.clone(), Arc::downgrade(&roles), scan, reads);
    let attachments = Attachments::open(&config.data)?;
    let control = Control {
        attachments,
        events: events.clone(),
        lan: lan.clone(),
        admin: Arc::new(AsyncMutex::new(None)),
        channels: Arc::new(AsyncMutex::new(
            if config.data.join("channels.json").exists() {
                store::read_json(&config.data.join("channels.json"))?
            } else {
                BTreeMap::new()
            },
        )),
        channels_file: config.data.join("channels.json"),
        stars: Arc::new(AsyncMutex::new(
            if config.data.join("stars.json").exists() {
                store::read_json(&config.data.join("stars.json"))?
            } else {
                BTreeSet::new()
            },
        )),
        stars_file: config.data.join("stars.json"),
        issues: Arc::new(AsyncMutex::new(BTreeMap::new())),
        requirements: Arc::new(AsyncMutex::new(BTreeMap::new())),
        traces: Arc::new(std::sync::Mutex::new(BTreeMap::new())),
        data: config.data.clone(),
        schedules: Arc::new(AsyncMutex::new(
            if config.data.join("schedules.json").exists() {
                let saved: Vec<serde_json::Value> =
                    store::read_json(&config.data.join("schedules.json"))?;
                saved
                    .into_iter()
                    .filter_map(|raw| {
                        match serde_json::from_value::<Schedule>(schedule::upgrade(raw)) {
                            Ok(s) => Some(s),
                            Err(e) => {
                                eprintln!("Ignoring unreadable schedule: {e}");
                                None
                            }
                        }
                    })
                    .filter(|s| match schedule::validate(s) {
                        Ok(()) => true,
                        Err(e) => {
                            eprintln!("Ignoring invalid schedule {}: {e}", s.id);
                            false
                        }
                    })
                    .collect()
            } else {
                Vec::new()
            },
        )),
        schedules_file: config.data.join("schedules.json"),
        schedule_runs: Arc::new(AsyncMutex::new(
            if config.data.join("schedule_runs.json").exists() {
                store::read_json(&config.data.join("schedule_runs.json"))?
            } else {
                BTreeMap::new()
            },
        )),
        schedule_runs_file: config.data.join("schedule_runs.json"),
        steered_file: config.data.join("steered.json"),
        roles: roles.clone(),
        roles_file: config.data.join("roles.json"),
        role_folder: role_folder.clone(),
        crontab: config.crontab.clone(),
        cron_command: schedule::command(
            &std::env::current_exe()?,
            (!config.supervised).then_some(config.state.as_path()),
        ),
        remotes: Arc::new(AsyncMutex::new(
            if config.data.join("remotes.json").exists() {
                store::read_json(&config.data.join("remotes.json"))?
            } else {
                Vec::new()
            },
        )),
        remotes_file: config.data.join("remotes.json"),
        tunnels: Tunnels::new(config.ssh.clone()),
        spawn_settings: Arc::new(AsyncMutex::new(spawn_settings)),
        spawn_file: config.data.join("spawn.json"),
        pending: Arc::default(),
        names: names.clone(),
        launches: launches.clone(),
        spawners: {
            let stand_in = config.terminal.clone();
            let home = config.home.clone();
            Arc::new(move |terminal| service::for_this_system(stand_in.as_deref(), terminal, &home))
        },
        launch_state: (!config.supervised).then(|| config.state.clone()),
        homes: [
            Some(config.home.clone()),
            std::fs::canonicalize(&config.home)
                .map_err(|e| eprintln!("Home folder not resolved for Projects: {e}"))
                .ok(),
        ]
        .into_iter()
        .flatten()
        .collect(),
        scratch_roots: [
            PathBuf::from("/tmp"),
            PathBuf::from("/private/tmp"),
            PathBuf::from("/var/folders"),
            PathBuf::from("/private/var/folders"),
            std::env::temp_dir(),
        ]
        .into(),
        user: user.clone(),
        codex_home: config.sources.codex_home.clone(),
        codex: config.codex.clone(),
        usage,
        live,
        remembered,
        phone: crate::phone::service::PhoneService::open(&config.data, config.notify)?,
    };
    match control.lan.view().await {
        Ok(lan) => {
            control
                .phone
                .resume(control.clone(), &lan.network.host)
                .await
        }
        Err(e) => eprintln!("Phone access did not start: {e:#}"),
    }
    tokio::spawn(control.clone().wake_codex_queues());
    tokio::spawn(control.clone().sweep_attachments());
    tokio::spawn(control.clone().deliver_playbooks());
    if let Err(e) = control.sync_tunnels().await {
        eprintln!("SSH tunnels did not start: {e:#}");
    }
    let mut messages = BTreeMap::new();
    // The history lists messages in first-seen order (REQ-019).
    let mut first_seen = store::FirstSeen::default();
    for mut envelope in store.messages()? {
        let recovered = domain::recover_delivery(&envelope.delivery);
        if recovered != envelope.delivery {
            envelope.delivery = recovered;
            store.save(&envelope)?;
        }
        first_seen.note(envelope.message_id);
        messages.insert(envelope.message_id, envelope);
    }
    let known_file = config.data.join("sessions.json");
    let mut known: BTreeMap<String, Session> = if known_file.exists() {
        store::read_json(&known_file)?
    } else {
        BTreeMap::new()
    };
    for session in known.values_mut() {
        if session.agent == Provider::Bridge && session.host.is_none() {
            session.project = discovery::project_name(&session.cwd);
        }
    }
    known.insert(user.to_string(), Session::user(&user));
    let mut bridge = Bridge {
        attachments: control.attachments.clone(),
        config,
        store,
        messages,
        first_seen,
        live: Vec::new(),
        known,
        bound: BTreeSet::new(),
        events: events.clone(),
        peers,
        listeners: JoinSet::new(),
        native_peers: crate::native_peers::NativePeers::default(),
        lan,
        live_sessions,
        remembered: remembered_dirs,
        tasks: JoinSet::new(),
        user,
        names,
        codex_waiting: BTreeMap::new(),
        taking_from_codex: BTreeSet::new(),
        discovered: discovery::Discovered::default(),
        launches,
        restarting: BTreeMap::new(),
        restart_failed: BTreeMap::new(),
        away_after_restart: BTreeSet::new(),
        channel_index: Default::default(),
    };
    bridge.index_all();
    // A failed first discovery (a Codex scan timing out under load) does not
    // stop the start: as in the loop, it is logged, the bridge starts with
    // the sessions it knows, and the next pass, 3 s on, fills in (REQ-050).
    // An agent that was read applies at once (REQ-015 A-1 D-1).
    let round = discovery::round(&bridge.config.sources, &discovery::Last::default()).await;
    log_round(&round, true);
    if round.any_read() {
        bridge.apply(round).await?;
    }
    // Discovery runs on its own from here, every 3 s after the previous one
    // finished; the loop only takes in its results.
    let mut discovery_task = {
        let events = events.clone();
        let sources = bridge.config.sources.clone();
        tokio::spawn(async move {
            let mut watcher = discovery::Watcher::default();
            let mut last_started = 0;
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {},
                    changed = discovery_requests.changed() => if changed.is_err() { break; },
                }
                let generation = *discovery_requests.borrow_and_update();
                let found = if generation != last_started {
                    watcher.discover_now(&sources).await
                } else {
                    watcher.discover(&sources).await
                };
                let failed = found
                    .part(&Provider::Claude)
                    .is_some_and(|part| part.why().is_some());
                last_started = generation;
                if events
                    .send(Event::Discovered {
                        round: found,
                        generation,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
                if failed {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            }
        })
    };
    for route in bridge.store.routes()? {
        if let Err(e) = bridge.bind_route(route).await {
            eprintln!("Reply route awaits recovery: {e:#}");
        }
    }
    let mut interval = tokio::time::interval(Duration::from_secs(3));
    let mut handlers = JoinSet::new();
    let mut terminate = platform::Terminate::new()?;
    let mut stopping = false;
    // The menu-bar icon lives as long as this bridge; dropping it ends it.
    #[cfg(target_os = "macos")]
    let _tray = if bridge.config.tray {
        std::env::current_exe()
            .and_then(|exe| {
                tokio::process::Command::new(exe)
                    .arg("tray")
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
            })
            .map_err(|e| eprintln!("Menu bar icon did not start: {e}"))
            .ok()
    } else {
        None
    };
    // The control socket exists only once the loop is about to accept
    // (REQ-050): until then a client's connect is refused at once instead
    // of waiting in the backlog. The lock and the history tidy came first.
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("SESSION_BRIDGE_TEST_START_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
    platform::remove_stale_endpoint(&socket)?;
    let mut listener = platform::Listener::bind(&socket)?;
    eprintln!(
        "session-bridge ready: {} ({} live sessions)",
        socket.display(),
        bridge.live.len()
    );
    loop {
        let can_take_peer = pending.len() + ready.len() < DISCOVERY_PENDING_LIMIT;
        tokio::select! {
            _=tokio::signal::ctrl_c() => break,
            _=terminate.recv() => break,
            accepted=listener.accept()=>{
                let mut stream=accepted?;let control=control.clone();
                handlers.spawn(async move {
                    transport::verify_peer(&stream)?;
                    let request=match transport::read_frame(&mut stream).await {
                        Ok(request)=>request,
                        Err(e)=>{transport::write_frame(&mut stream,&Reply::Error{message:e.to_string()}).await?;return Ok::<_,anyhow::Error>(());}
                    };
                    let peer=platform::peer_pid(&stream);
                    transport::write_frame(&mut stream,&control.call_from(peer,request).await).await
                });
            },
            Some((event, resumed))=async {
                if let Some(item) = ready.pop_front() {
                    if item.deadline.is_some_and(|deadline| deadline <= tokio::time::Instant::now()) {
                        item.event.refuse_discovery("Session discovery timed out");
                        return Some((None, true));
                    }
                    return Some((Some(item.event), true));
                }
                tokio::select! {
                    event = receiver.recv() => event.map(|event| (Some(event), false)),
                    peer = peer_receiver.recv(), if can_take_peer => peer.map(|(route, frame)| (Some(Event::Peer(route, frame)), false)),
                }
            } => {
                let Some(event) = event else { continue; };
                if event.disconnected() { continue; }
                if !resumed && event.needs_discovery(&bridge) {
                    if pending.len() + ready.len() >= DISCOVERY_PENDING_LIMIT {
                        event.refuse_discovery("Too many requests waiting for session discovery");
                    } else {
                        discovery_generation += 1;
                        let deadline = (!matches!(event, Event::Peer(..))).then(|| tokio::time::Instant::now() + DISCOVERY_DEADLINE);
                        pending.push_back(PendingDiscovery { event, generation: discovery_generation, deadline });
                        discover_now.send_replace(discovery_generation);
                    }
                    continue;
                }
                match event {
                Event::PipelineNotification { project, target, message, reply } => {
                    let result = bridge.enqueue_pipeline(&project, &target, message).await
                        .unwrap_or_else(|e| Reply::Error { message: format!("{e:#}") });
                    if reply.send(result).is_err() { eprintln!("Pipeline notification response disconnected"); }
                },
                Event::Rpc(request,response)=>{
                    let reply=bridge.handle_request(*request).await.unwrap_or_else(|e|Reply::Error{message:format!("{e:#}")});
                    if response.send(reply).is_err(){eprintln!("Client disconnected before bridge response");}
                },
                Event::Peer(route,frame)=>if let Err(e)=bridge.handle_peer(route,*frame).await {eprintln!("Rejected peer message: {e:#}");},
                Event::List{sender,project,reply}=>{
                    if reply.send(bridge.list_local(sender,project).await).is_err(){eprintln!("Client disconnected before listing");}
                },
                Event::CallerSessions{sender,reply}=>{
                    if reply.send(bridge.caller_sessions(sender).await).is_err(){eprintln!("Client disconnected before caller discovery");}
                },
                Event::QueuedCodexPosts(reply)=>{
                    let posts=bridge.messages.values()
                        .filter(|e| matches!(e.delivery,Delivery::Queued | Delivery::Uncertain{..}) && e.recipient.provider==Provider::Codex)
                        .map(|e| {
                            let (attempt, attempt_unreadable) = match bridge.store.codex_attempt(e.message_id) {
                                Ok(attempt) => (attempt, false),
                                Err(error) => { eprintln!("Cannot read Codex attempt for {}: {error:#}", e.message_id); (None, true) }
                            };
                            wake::QueuedPost{thread:e.recipient.id,message_id:e.message_id,created_at:e.created_at,from_user:e.sender.provider==Provider::User,scheduled:e.scheduled,text:e.message.clone(),codex_item:e.codex_item.clone(),codex_store:e.codex_store,queued:e.delivery==Delivery::Queued,attempt,attempt_unreadable}
                        }).collect();
                    if reply.send(posts).is_err(){eprintln!("Codex queue check stopped before its answer");}
                },
                Event::CodexCleanup{message,thread,item,client,reply}=>{
                    let current = bridge.messages.get(&message).is_some_and(|m| {
                        m.recipient.provider == Provider::Codex && m.recipient.id == thread
                            && matches!(m.delivery, Delivery::Queued | Delivery::Uncertain{..} | Delivery::Delivered)
                            && (m.delivery != Delivery::Delivered || client.is_some())
                            && codex_outcome_applies(m.codex_item.as_deref(), Some(item.as_str()), m.edited)
                    });
                    let attempt_ok = match bridge.store.codex_attempt(message) {
                        Ok(attempt) => cleanup_attempt_matches(attempt.as_ref(), thread, client),
                        Err(e) => { eprintln!("Cannot inspect Codex cleanup attempt {message}: {e:#}"); false },
                    };
                    let reserved = current && attempt_ok && bridge.taking_from_codex.insert(message);
                    if reply.send(reserved).is_err() && reserved { bridge.taking_from_codex.remove(&message); }
                },
                Event::Removing{message_id,on}=>{
                    if on {bridge.taking_from_codex.insert(message_id);} else {bridge.taking_from_codex.remove(&message_id);}
                },
                Event::CodexOutcomes(outcomes)=>for (id,item,delivery) in outcomes {
                    if !bridge.taking_from_codex.contains(&id) && bridge.messages.get(&id).is_some_and(|m| m.delivery==Delivery::Queued && codex_outcome_applies(m.codex_item.as_deref(),item.as_deref(),m.edited))
                        && let Err(e)=bridge.set_delivery(id,delivery) {
                        eprintln!("Message {id}: {e:#}");
                    }
                },
                Event::CodexReceipt{message,client,thread,queued_item,receipt,reply}=>{
                    let mut confirmed = false;
                    if !bridge.taking_from_codex.contains(&message)
                        && bridge.messages.get(&message).is_some_and(|m| m.recipient.provider == Provider::Codex && m.recipient.id == thread && matches!(m.delivery, Delivery::Queued | Delivery::Uncertain{..})) {
                        match bridge.store.codex_attempt(message) {
                            Ok(Some(mut attempt)) if receipt_attempt_matches(&attempt, thread, client, queued_item.as_deref(), bridge.messages.get(&message).and_then(|m| m.codex_item.as_deref())) => {
                                attempt.receipt = Some(receipt);
                                match bridge.store.save_codex_attempt(message, &attempt).and_then(|()| bridge.set_delivery(message, Delivery::Delivered)) {
                                    Ok(()) => confirmed = true,
                                    Err(e) => eprintln!("Cannot record Codex receipt for {message}: {e:#}"),
                                }
                            }
                            Ok(_) => {},
                            Err(e) => eprintln!("Cannot read Codex attempt for {message}: {e:#}"),
                        }
                    }
                    if reply.send(confirmed).is_err() { eprintln!("Codex receipt check stopped before its answer"); }
                },
                Event::Restarting{session_id,name,pid,until}=>match until {
                    Some(0) if pid == 0=>{
                        bridge.restarting.remove(&session_id);
                        bridge.away_after_restart.insert(session_id.clone());
                        bridge.restart_failed.insert(session_id,(name,now()?));
                    },
                    Some(until)=>{bridge.restart_failed.remove(&session_id);bridge.restarting.insert(session_id,(name,until,pid));},
                    None=>{bridge.restarting.remove(&session_id);},
                },
                Event::Closed{session_id}=>{
                    bridge.live.retain(|s|s.session_id!=session_id);
                    bridge.restart_failed.remove(&session_id);
                    bridge.restarting.remove(&session_id);
                    bridge.away_after_restart.remove(&session_id);
                    bridge.live_sessions.send_replace(bridge.live.clone());
                },
                Event::Edit{op,items,text,codex,reply}=>{
                    if reply.send(bridge.edit(op,items,text,codex).await).is_err(){eprintln!("Page left before the edit's answer");}
                },
                Event::CodexWaiting(waiting)=>{
                    bridge.codex_waiting=waiting;
                    if overlay_codex_waiting(&mut bridge.live,&bridge.codex_waiting) {bridge.live_sessions.send_replace(bridge.live.clone());}
                },
                Event::RemoteSeen(sessions)=>if let Err(e)=bridge.remember_remote(sessions){eprintln!("Could not record remote sessions: {e:#}");},
                Event::Discovered{round,generation}=>{
                    // A failed part keeps what the bridge took in last, which
                    // a refresh may have made newer than the watcher's (#78).
                    let round=round.retain(&bridge.last_round(),&discovery::is_alive);
                    log_round(&round,false);
                    let claude_scanned = round.scanned(&Provider::Claude);
                    let result = if round.any_read() { bridge.apply(round).await } else { Err(anyhow::anyhow!("Session discovery failed")) };
                    while pending.front().is_some_and(|item| item.generation <= generation) {
                        let Some(mut item) = pending.pop_front() else { break; };
                        if matches!(item.event, Event::Peer(..)) && (!claude_scanned || result.is_err()) {
                            discovery_generation += 1;
                            item.generation = discovery_generation;
                            pending.push_back(item);
                            discover_now.send_replace(discovery_generation);
                            continue;
                        }
                        match &result {
                            Ok(()) => ready.push_back(item),
                            Err(e) => item.event.refuse_discovery(&format!("Session discovery failed: {e:#}")),
                        }
                    }
                    if let Err(e)=result {eprintln!("Applying discovered sessions failed: {e:#}");}
                },
                Event::Forwarded{id,outcome}=>if let Err(e)=bridge.complete_forward(id,outcome){eprintln!("Forwarded message {id}: {e:#}");},
                Event::Shutdown=>{eprintln!("Shutdown requested");stopping=true;break;},
                }
            },
            _=pending_tick.tick()=>{
                let mut retained = VecDeque::new();
                while let Some(item) = pending.pop_front() {
                    if item.deadline.is_some_and(|deadline| deadline <= tokio::time::Instant::now()) {
                        item.event.refuse_discovery("Session discovery timed out");
                    } else if !item.event.disconnected() {
                        retained.push_back(item);
                    }
                }
                pending = retained;
            },
            Some(inbound)=inbound_receiver.recv()=>if let Err(e)=bridge.handle_inbound(inbound).await{eprintln!("Paired bridge request failed: {e:#}");},
            Some(result)=bridge.tasks.join_next()=>if let Err(e)=result.context("Background task panicked").and_then(|r|r){eprintln!("{e:#}");},
            _=interval.tick()=>{
                for route in bridge.store.routes()? {
                    if !bridge.bound.contains(&route.socket)
                        && let Err(e)=bridge.bind_route(route).await {
                        eprintln!("Reply route recovery pending: {e:#}");
                    }
                }
                let pending:Vec<_>=bridge.messages.values().filter(|m|matches!(m.delivery,Delivery::Pending{..})).map(|m|m.message_id).collect();
                for id in pending {if let Err(e)=bridge.dispatch(id).await{eprintln!("Pending message {id}: {e:#}");}}
            },
            Some(result)=handlers.join_next()=>if let Err(e)=result.context("Client handler panicked").and_then(|r|r){eprintln!("Client request failed: {e:#}");},
            Some(result)=bridge.listeners.join_next()=>{result.context("Reply listener panicked")??;},
            result=&mut discovery_task=>{
                eprintln!("Session discovery worker stopped: {result:?}");
                break;
            },
        }
    }
    for item in pending.into_iter().chain(ready) {
        item.event
            .refuse_discovery("Bridge stopped during session discovery");
    }
    discovery_task.abort();
    if stopping {
        // Let the request that asked for the shutdown receive its answer.
        let drained = tokio::time::timeout(Duration::from_secs(2), async {
            while handlers.join_next().await.is_some() {}
        });
        if drained.await.is_err() {
            eprintln!("Stopping with client requests still open");
        }
    }
    handlers.abort_all();
    control.tunnels.stop_all().await;
    bridge.lan.stop().await;
    bridge.tasks.abort_all();
    bridge.native_peers.shutdown().await?;
    bridge.listeners.abort_all();
    platform::remove_endpoint(&socket)?;
    for path in bridge.bound {
        platform::remove_endpoint(&path)?;
    }
    drop(lock);
    Ok(())
}
/// Whether an outcome about Codex queue item `about` applies to a message
/// whose own item is `current` (REQ-046): the same item, or an unedited
/// message from before items were recorded (or Codex printed none). Pure.
/// An edited message always has its own fresh queue history: without an
/// item of its own, an outcome about some earlier item never applies.
fn codex_outcome_applies(current: Option<&str>, about: Option<&str>, edited: bool) -> bool {
    match (current, about) {
        (Some(current), Some(about)) => current == about,
        (None, _) => !edited,
        (Some(_), None) => true,
    }
}
/// What a send carries besides its text: whether a schedule sent it, the
/// user's images (REQ-051) and the channel post it is a copy of (#42).
#[derive(Debug, Default)]
struct SendExtras {
    scheduled: bool,
    attachments: Vec<Attached>,
    post: Option<Uuid>,
}
/// The launch records' file in the data folder (REQ-049).
const LAUNCHES: &str = "launches.json";
/// A session as `sessions.json` remembers it: without what it waits for
/// or works on, which hold only while it is live (REQ-042, REQ-043 A-2).
fn remembered(session: &Session) -> Session {
    Session {
        waiting_for: None,
        restart: None,
        working_on: None,
        no_issue: false,
        ..session.clone()
    }
}
/// Sets what each live local Codex session waits for from the last sweep
/// (REQ-042); whether anything changed. Pure.
fn overlay_codex_waiting(live: &mut [Session], waiting: &BTreeMap<Uuid, String>) -> bool {
    let mut changed = false;
    for session in live
        .iter_mut()
        .filter(|s| s.host.is_none() && s.agent == Provider::Codex)
    {
        let label = SessionId::parse(&session.session_id)
            .ok()
            .and_then(|id| waiting.get(&id.id).cloned());
        if session.waiting_for != label {
            session.waiting_for = label;
            changed = true;
        }
    }
    changed
}
fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}
/// Logs what a round leaves to say per agent (REQ-015 A-1 D-5); at the
/// start, a failed agent's line keeps the start's wording (REQ-050).
fn log_round(round: &discovery::Round, start: bool) {
    for agent in [Provider::Codex, Provider::Claude] {
        let Some(part) = round.part(&agent) else {
            continue;
        };
        let Some(line) = discovery::report(&agent, part) else {
            continue;
        };
        if start && part.why().is_some() {
            eprintln!("Session discovery failed at start; the next pass retries: {line}");
        } else {
            eprintln!("{line}");
        }
    }
}
impl Bridge {
    /// The live local sessions per agent already read, for a round to keep.
    fn last_round(&self) -> discovery::Last {
        let of = |agent: Provider| {
            self.discovered.has(&agent).then(|| {
                self.live
                    .iter()
                    .filter(|s| s.agent == agent && s.host.is_none())
                    .cloned()
                    .collect()
            })
        };
        discovery::Last {
            codex: of(Provider::Codex),
            claude: of(Provider::Claude),
        }
    }
    /// Takes in a discovery's round.
    async fn apply(&mut self, round: discovery::Round) -> Result<()> {
        let mut live = round.sessions();
        self.name_sessions(&mut live).await?;
        for session in &live {
            self.known
                .insert(session.session_id.clone(), remembered(session));
        }
        store::write_json(&self.config.data.join("sessions.json"), &self.known)?;
        // Whether this round really read a session's agent: a failed read
        // keeps the last sessions, which lack every session left out of the
        // live set, so not finding a session there proves nothing (#82).
        let scanned =
            |id: &str| domain::SessionId::parse(id).is_ok_and(|s| round.scanned(&s.provider));
        // A session the bridge closed stays out while its thread is
        // discovered (#82 B-5, OQ-2).
        let hidden = {
            let discovered: BTreeSet<&str> = live.iter().map(|s| s.session_id.as_str()).collect();
            self.hidden_closed(&discovered, &scanned)?
        };
        // Each discovered session's own process (#82, B-4), from every
        // discovered session: a hidden or away one is never in self.live.
        let now = now()?;
        let (back, clients) = {
            let launches = self
                .launches
                .lock()
                .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
            let back: BTreeMap<String, Option<u32>> = live
                .iter()
                .map(|s| {
                    let record = launches.sessions.get(&s.session_id);
                    (
                        s.session_id.clone(),
                        crate::spawn::launch::back_pid(record, s.pid, s.client_pid),
                    )
                })
                .collect();
            let clients: BTreeSet<String> = launches
                .sessions
                .iter()
                .filter(|(_, r)| r.client_pid.is_some())
                .map(|(id, _)| id.clone())
                .collect();
            (back, clients)
        };
        // A restarted session that is back, or whose window ended, is no
        // longer restarting; from then on REQ-038 applies (REQ-049 M-2).
        let failed = &mut self.restart_failed;
        self.restarting.retain(|id, (name, until, old)| {
            // Back once listed under a process other than the one ended: a
            // Codex client of the app server under a new client (#82, B-4).
            let back = back
                .get(id)
                .is_some_and(|pid| pid.is_some_and(|p| p != *old));
            if !back && *until <= now {
                eprintln!("{name} did not come back from its restart within its window");
                failed.insert(id.clone(), (name.clone(), now));
            }
            !back && *until > now
        });
        // How long the page is told (launch::failed_kept): a Codex session of
        // the app server until it is back or a real scan no longer finds its
        // thread, never by time; any other until it is listed again, for a
        // while.
        self.restart_failed.retain(|id, (_, at)| {
            crate::spawn::launch::failed_kept(
                clients.contains(id),
                back.get(id).copied(),
                scanned(id),
                *at,
                now,
            )
        });
        // A Codex session of the app server whose restart did not come back
        // still has its thread loaded but no window: it is away, out of the
        // live set, so delivery, wake and steer never start a turn there; its
        // messages wait as pending (root's decision on #82 B-4).
        self.away_after_restart = self
            .restart_failed
            .keys()
            .filter(|id| clients.contains(*id))
            .cloned()
            .collect();
        let away = &self.away_after_restart;
        self.live = live
            .into_iter()
            .filter(|s| {
                !s.is_subagent() && !hidden.contains(&s.session_id) && !away.contains(&s.session_id)
            })
            .collect();
        overlay_codex_waiting(&mut self.live, &self.codex_waiting);
        // Before the refusal below, so it sees the agents read this round.
        self.discovered.take(&round);
        self.refuse_paused_for_ended()?;
        self.live_sessions.send_replace(self.live.clone());
        let remembered = crate::projects::remembered(self.known.values());
        self.remembered.send_if_modified(|dirs| {
            let changed = *dirs != remembered;
            *dirs = remembered;
            changed
        });
        self.native_peers.sync(&self.config, &self.live).await?;
        Ok(())
    }
    /// The sessions the bridge closed whose thread is still discovered
    /// (#82 B-5); the close mark of a thread that a real scan no longer
    /// found ends (never on a part kept after a failed read), and
    /// launches.json is written then (a failed write is logged and kept in
    /// memory, as for every launch record).
    fn hidden_closed(
        &self,
        discovered: &BTreeSet<&str>,
        scanned: &dyn Fn(&str) -> bool,
    ) -> Result<BTreeSet<String>> {
        let mut launches = self
            .launches
            .lock()
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
        let (hidden, ended) = crate::spawn::launch::hidden_closed(&launches, discovered, scanned);
        if !ended.is_empty() {
            let mut next = launches.clone();
            for id in &ended {
                if let Some(record) = next.sessions.get_mut(id) {
                    *record = crate::spawn::launch::marked_closed(record, None);
                }
            }
            if let Err(e) = store::write_json(&self.config.data.join(LAUNCHES), &next) {
                eprintln!("Writing {LAUNCHES} failed; kept in memory: {e:#}");
            }
            *launches = next;
        }
        Ok(hidden)
    }
    /// Gives started sessions their names (REQ-028).
    async fn name_sessions(&mut self, live: &mut [Session]) -> Result<()> {
        let waiting = self
            .names
            .lock()
            .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?
            .pids
            .clone();
        let parents = if waiting.is_empty() {
            BTreeMap::new()
        } else {
            crate::spawn::process::parent_pids().await?
        };
        let mut names = self
            .names
            .lock()
            .map_err(|_| anyhow::anyhow!("Session names are unavailable"))?;
        // A launched process that ended before it became a session is dropped.
        names.pids.retain(|pid, _| discovery::is_alive(*pid));
        let now = now()?;
        if names.apply(live, &parents, now) {
            store::write_json(&self.config.data.join("names.json"), &*names)?;
        }
        // Launch records (REQ-049): kept once a start is seen under its
        // id; live sessions' last use refreshed hourly; 30 days after.
        let bound = std::mem::take(&mut names.bound_records);
        drop(names);
        let ids: Vec<String> = live.iter().map(|s| s.session_id.clone()).collect();
        let mut launches = self
            .launches
            .lock()
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
        let mut next = launches.seen(&ids, now).unwrap_or_else(|| launches.clone());
        let changed = !bound.is_empty() || next != *launches;
        next.sessions.extend(bound);
        if changed {
            // Launch records never block the bridge: a failed write is
            // logged, the records are kept in memory, and the next change
            // writes them again.
            if let Err(e) = store::write_json(&self.config.data.join(LAUNCHES), &next) {
                eprintln!("Writing {LAUNCHES} failed; kept in memory: {e:#}");
            }
            *launches = next;
        }
        // A Codex client of the app server is known by its own pid (#82).
        for session in live.iter_mut() {
            session.client_pid = crate::spawn::launch::live_client(
                launches.sessions.get(&session.session_id),
                discovery::is_alive,
            );
        }
        Ok(())
    }
    fn project_scope(
        &self,
        sender: Option<&str>,
        project: Option<String>,
    ) -> Result<Option<String>> {
        let project = match (project, sender) {
            (Some(project), _) => Some(project),
            (None, Some(sender)) => Some(
                self.known
                    .get(sender)
                    .context("Cannot resolve caller project: sender session is not registered")?
                    .cwd
                    .to_str()
                    .context("Caller directory is not valid UTF-8")?
                    .to_owned(),
            ),
            (None, None) => None,
        };
        if let Some(project) = &project {
            domain::validate_project(project)?;
        }
        Ok(project)
    }
    /// Refresh and validate the caller before returning all local sessions.
    /// One event owns both steps: a stale watcher round cannot replace the
    /// refreshed snapshot between caller validation and the control operation.
    async fn caller_sessions(&mut self, sender: Option<String>) -> ListResult {
        if let Some(id) = &sender {
            anyhow::ensure!(
                self.live.iter().any(|session| &session.session_id == id)
                    && !self.restarting.contains_key(id),
                "The calling session is not live on this laptop"
            );
            self.list_local(sender, None).await?;
        }
        self.list_local(None, None).await
    }

    /// This laptop's sessions in the resolved scope, and that scope.
    async fn list_local(
        &mut self,
        sender: Option<String>,
        project: Option<String>,
    ) -> Result<(Reply, Option<String>)> {
        if let Some(sender) = &sender {
            anyhow::ensure!(
                !self
                    .known
                    .get(sender)
                    .is_some_and(|s| s.agent == Provider::Bridge),
                "Bridge notifications cannot be callers"
            );
        }
        let project = self.project_scope(sender.as_deref(), project)?;
        let mut recent_messages: Vec<crate::protocol::Receipt> = self
            .messages
            .values()
            .filter(|m| sender.as_ref().is_some_and(|s| s == &m.sender.to_string()))
            .filter(|m| {
                project.as_ref().is_none_or(|p| {
                    self.known
                        .get(&m.recipient.to_string())
                        .is_some_and(|s| s.matches_project(p))
                })
            })
            .map(Into::into)
            .collect();
        recent_messages.sort_by_key(|m| std::cmp::Reverse(m.created_at));
        recent_messages.truncate(10);
        // A session being restarted is listed as restarting while it is
        // away (REQ-049 P-2).
        let away = self.restarting.keys().filter_map(|id| {
            (!self.live.iter().any(|s| &s.session_id == id))
                .then(|| self.known.get(id))
                .flatten()
                .map(|s| Session {
                    status: "restarting".into(),
                    pid: 0,
                    socket: None,
                    waiting_for: None,
                    restart: None,
                    ..s.clone()
                })
        });
        // Only a bridge-started Codex client has a recoverable lost thread.
        let recoverable: BTreeSet<String> = self
            .launches
            .lock()
            .map(|launches| {
                launches
                    .sessions
                    .iter()
                    .filter(|(_, record)| {
                        record.agent == crate::spawn::Agent::Codex && record.client_pid.is_some()
                    })
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .map_err(|_| anyhow::anyhow!("Launch records are unavailable"))?;
        // A restart that did not come back is listed so, in the session's
        // place, for a while (REQ-049 M-2).
        let failed = self.restart_failed.keys().filter_map(|id| {
            (!self.live.iter().any(|s| &s.session_id == id))
                .then(|| self.known.get(id))
                .flatten()
                .map(|s| Session {
                    status: crate::spawn::launch::DID_NOT_COME_BACK.into(),
                    pid: 0,
                    socket: None,
                    waiting_for: None,
                    restart: recoverable.contains(id).then_some(discovery::RestartView {
                        ok: Some(true),
                        refused: None,
                        holds_root: None,
                    }),
                    ..s.clone()
                })
        });
        // Whether each can be restarted (REQ-049 P-1), cheaply: its launch
        // record and whether its process is its own.
        let records: BTreeSet<String> = self
            .launches
            .lock()
            .map(|l| l.sessions.keys().cloned().collect())
            .unwrap_or_default();
        let listed = self.live.iter().map(|s| {
            // A Codex client of the app server runs in its own client (#82).
            let own = s.client_pid.unwrap_or(s.pid);
            let shared = own <= 1
                || self
                    .live
                    .iter()
                    .filter(|o| o.pid == own || o.client_pid == Some(own))
                    .count()
                    > 1;
            let view = match crate::spawn::launch::listed_restart(
                &s.name,
                records.contains(&s.session_id),
                shared,
            ) {
                Ok(()) => discovery::RestartView {
                    ok: Some(true),
                    refused: None,
                    holds_root: None,
                },
                Err(why) => discovery::RestartView {
                    ok: None,
                    refused: Some(why.to_string()),
                    holds_root: None,
                },
            };
            match self.restarting.get(&s.session_id) {
                // Its old process may still be listed until discovery runs.
                Some(_) => Session {
                    status: "restarting".into(),
                    restart: None,
                    ..s.clone()
                },
                None => Session {
                    restart: Some(view),
                    ..s.clone()
                },
            }
        });
        let reply = Reply::Sessions {
            sessions: listed
                .chain(away)
                .chain(failed)
                .filter(|s| project.as_ref().is_none_or(|p| s.matches_project(p)))
                .collect(),
            recent_messages,
            unavailable_hosts: Vec::new(),
            headroom: None,
        };
        Ok((reply, project))
    }
    /// Records sessions listed by paired bridges; a local session always wins.
    fn remember_remote(&mut self, sessions: Vec<Session>) -> Result<()> {
        let mut changed = false;
        for session in sessions.into_iter().filter(|s| s.host.is_some()) {
            if self
                .known
                .get(&session.session_id)
                .is_some_and(|known| known.host.is_none())
            {
                continue;
            }
            self.known
                .insert(session.session_id.clone(), remembered(&session));
            changed = true;
        }
        if changed {
            store::write_json(&self.config.data.join("sessions.json"), &self.known)?;
        }
        Ok(())
    }
    async fn handle_inbound(&mut self, inbound: Inbound) -> Result<()> {
        match inbound {
            Inbound::Forward {
                from,
                message,
                reply,
            } => {
                let (answer, accepted) = match self.accept_forward(&from, message) {
                    Ok((delivery, accepted)) => (PeerReply::Accepted { delivery }, accepted),
                    Err(e) => (
                        PeerReply::Error {
                            message: format!("{e:#}"),
                        },
                        None,
                    ),
                };
                if reply.send(answer).is_err() {
                    eprintln!("Paired bridge {} left before the answer", from.label);
                }
                match accepted {
                    Some(id) => self.dispatch(id).await,
                    None => Ok(()),
                }
            }
            Inbound::Status {
                from,
                message_id,
                delivery,
            } => {
                let message = self
                    .messages
                    .get(&message_id)
                    .context("Status for an unknown message")?;
                anyhow::ensure!(
                    self.known
                        .get(&message.recipient.to_string())
                        .and_then(|s| s.host.as_deref())
                        == Some(from.label.as_str()),
                    "Status from {} for a message it does not own",
                    from.label
                );
                match apply_remote_status(&message.delivery, &delivery) {
                    Some(next) => self.set_delivery(message_id, next),
                    None => Ok(()),
                }
            }
        }
    }
    /// Saves a message forwarded by a paired bridge for a local session.
    /// Returns its delivery and, when new, its id for dispatch.
    fn accept_forward(
        &mut self,
        from: &PairedPeer,
        message: ForwardedMessage,
    ) -> Result<(Delivery, Option<Uuid>)> {
        domain::validate_message(&message.message)?;
        if let Some(project) = &message.project {
            domain::validate_project(project)?;
        }
        let sender = &message.sender;
        anyhow::ensure!(
            sender.session_id.provider == sender.agent,
            "Sender agent does not match its session"
        );
        for text in [&sender.project, &sender.name] {
            anyhow::ensure!(
                !text.trim().is_empty() && !text.contains('\0'),
                "Invalid sender metadata"
            );
        }
        anyhow::ensure!(
            sender.cwd.to_str().is_some_and(|c| !c.contains('\0')),
            "Invalid sender directory"
        );
        let recipient = self
            .known
            .get(&message.recipient.to_string())
            .context("Recipient session is unknown on this laptop")?;
        anyhow::ensure!(
            recipient.host.is_none(),
            "Recipient is not a session on this laptop"
        );
        anyhow::ensure!(
            !recipient.is_subagent(),
            "Subagents are managed by their parent sessions"
        );
        if let Some(project) = &message.project {
            anyhow::ensure!(
                recipient.matches_project(project),
                "Recipient does not match project filter: {project}"
            );
        }
        let sender_key = sender.session_id.to_string();
        anyhow::ensure!(
            self.known
                .get(&sender_key)
                .is_none_or(|s| s.host.as_deref() == Some(from.label.as_str())),
            "Sender session belongs to another host"
        );
        self.known.insert(
            sender_key.clone(),
            Session {
                session_id: sender_key,
                agent: sender.agent.clone(),
                project: sender.project.clone(),
                cwd: sender.cwd.clone(),
                name: sender.name.clone(),
                status: "remote".into(),
                kind: "session".into(),
                host: Some(from.label.to_string()),
                waiting_for: None,
                restart: None,
                working_on: None,
                no_issue: false,
                pid: 0,
                client_pid: None,
                socket: None,
            },
        );
        store::write_json(&self.config.data.join("sessions.json"), &self.known)?;
        if let Some(existing) = self.messages.get(&message.message_id) {
            anyhow::ensure!(
                existing.sender == message.sender.session_id
                    && existing.recipient == message.recipient
                    && existing.message == message.message,
                "Duplicate message ID with different content"
            );
            return Ok((existing.delivery.clone(), None));
        }
        let delivery = Delivery::Pending {
            reason: format!("Forwarded from {}; waiting for destination", from.label),
        };
        let envelope = Envelope {
            message_id: message.message_id,
            sender: message.sender.session_id,
            recipient: message.recipient,
            message: message.message,
            project: message.project,
            delivery: delivery.clone(),
            created_at: now()?,
            scheduled: message.scheduled,
            edited: false,
            previous: Vec::new(),
            codex_item: None,
            codex_store: None,
            post: None,
            attachments: Vec::new(),
        };
        self.store.save(&envelope)?;
        self.first_seen.note(envelope.message_id);
        self.messages.insert(envelope.message_id, envelope.clone());
        self.index_message(envelope.message_id);
        Ok((delivery, Some(envelope.message_id)))
    }
    /// Hands a message for a session on a paired laptop to that laptop's bridge.
    fn forward(&mut self, id: Uuid, host: String) -> Result<()> {
        let message = self.messages.get(&id).context("Unknown message")?.clone();
        let sender = self
            .known
            .get(&message.sender.to_string())
            .context("Missing sender metadata")?
            .clone();
        if sender.host.is_some() {
            return self.set_delivery(
                id,
                Delivery::Refused {
                    reason: "Messages are not relayed between other laptops".into(),
                },
            );
        }
        if let Some(project) = &message.project
            && !self
                .known
                .get(&message.recipient.to_string())
                .is_some_and(|s| s.matches_project(project))
        {
            return self.set_delivery(
                id,
                Delivery::Refused {
                    reason: format!("Recipient no longer matches project filter: {project}"),
                },
            );
        }
        let forwarded = ForwardedMessage {
            message_id: id,
            sender: RemoteSender {
                session_id: message.sender.clone(),
                agent: sender.agent,
                project: sender.project,
                cwd: sender.cwd,
                name: sender.name,
            },
            recipient: message.recipient,
            message: message.message,
            project: message.project,
            scheduled: message.scheduled,
        };
        self.set_delivery(id, Delivery::Dispatching)?;
        let (lan, events) = (self.lan.clone(), self.events.clone());
        self.tasks.spawn(async move {
            let outcome = lan.forward(&host, forwarded).await;
            events
                .send(Event::Forwarded { id, outcome })
                .await
                .context("Bridge stopped during a forward")
        });
        Ok(())
    }
    fn complete_forward(&mut self, id: Uuid, outcome: ForwardOutcome) -> Result<()> {
        let current = &self.messages.get(&id).context("Unknown message")?.delivery;
        match complete_forward(current, &outcome) {
            Some(next) => self.set_delivery(id, next),
            None => Ok(()),
        }
    }
    async fn handle_request(&mut self, request: Request) -> Result<Reply> {
        match request {
            Request::NativePeer { recipient, frame } => {
                let recipient = SessionId::parse(&recipient)?;
                anyhow::ensure!(
                    recipient.provider == Provider::Codex,
                    "Native bridge peers target Codex only"
                );
                anyhow::ensure!(
                    self.known
                        .get(&recipient.to_string())
                        .is_some_and(|s| !s.is_subagent()),
                    "Unknown parent Codex recipient"
                );
                self.handle_peer(
                    Route {
                        socket: self.config.socket(),
                        recipient,
                    },
                    *frame,
                )
                .await?;
                Ok(Reply::Health {
                    pid: std::process::id(),
                })
            }
            Request::Health => Ok(Reply::Health {
                pid: std::process::id(),
            }),
            Request::List { sender, project } => Ok(self.list_local(sender, project).await?.0),
            Request::Network { .. }
            | Request::Lan
            | Request::Pair { .. }
            | Request::PairCode { .. }
            | Request::Unpair { .. }
            | Request::Admin => anyhow::bail!("Network setup is handled outside the message loop"),
            Request::Status => {
                let mut messages: Vec<crate::protocol::Receipt> =
                    self.messages.values().map(Into::into).collect();
                messages.sort_by_key(|m| std::cmp::Reverse(m.created_at));
                messages.truncate(100);
                Ok(Reply::Status {
                    pid: std::process::id(),
                    sessions: self.live.len(),
                    messages,
                    headroom: None,
                })
            }
            Request::Send {
                sender,
                session_id,
                message,
                project,
            } => {
                domain::validate_message(&message)?;
                if let Some(project) = &project {
                    domain::validate_project(project)?;
                }
                let sender = SessionId::parse(&sender)?;
                anyhow::ensure!(
                    sender.provider != Provider::User,
                    "Only the admin page sends messages as the user"
                );
                anyhow::ensure!(
                    matches!(sender.provider, Provider::Codex | Provider::Claude),
                    "Only native agent sessions send peer messages; bridge notifications originate internally"
                );
                let recipient = SessionId::parse(&session_id)?;
                anyhow::ensure!(
                    self.known.contains_key(&sender.to_string()),
                    "Sender session is not registered"
                );
                let project = self.project_scope(Some(&sender.to_string()), project)?;
                self.enqueue(sender, recipient, message, project, SendExtras::default())
                    .await
            }
            Request::UserSend {
                session_id,
                message,
                channel,
                scheduled,
                team_report: _,
                attachments: _,
                attached,
                post,
            } => {
                domain::validate_message(&crate::attachments::delivered_text(&message, &attached))?;
                let recipient = SessionId::parse(&session_id)?;
                anyhow::ensure!(
                    matches!(recipient.provider, Provider::Codex | Provider::Claude),
                    "Send to an agent session"
                );
                // Images stay on this laptop (REQ-051 S-2): nothing is sent.
                if !attached.is_empty()
                    && let Some(host) = self
                        .known
                        .get(&recipient.to_string())
                        .and_then(|s| s.host.clone())
                {
                    return Err(crate::attachments::AttachError::Remote(host).into());
                }
                let (sender, project) = match channel {
                    Some(project) => (self.channel_address(&project)?, Some(project)),
                    None => (self.user.clone(), None),
                };
                let extras = SendExtras {
                    scheduled,
                    attachments: attached,
                    post,
                };
                self.enqueue(sender, recipient, message, project, extras)
                    .await
            }
            Request::ChannelSend { .. }
            | Request::AttachmentBegin { .. }
            | Request::AttachmentChunk { .. }
            | Request::AttachmentFinish { .. }
            | Request::AttachmentCancel { .. }
            | Request::AttachmentThumb { .. }
            | Request::AttachmentRead { .. }
            | Request::AttachmentsUsage
            | Request::AttachmentsDeleteAll
            | Request::Shutdown
            | Request::Channels
            | Request::ChannelDefault { .. }
            | Request::Schedules
            | Request::SaveSchedule { .. }
            | Request::DeleteSchedule { .. }
            | Request::RunSchedule { .. }
            | Request::Roles
            | Request::SaveRole { .. }
            | Request::DeleteRole { .. }
            | Request::AssignRole { .. }
            | Request::OpenRolesFolder
            | Request::Remotes
            | Request::AddRemote { .. }
            | Request::RemoveRemote { .. }
            | Request::Spawn { .. }
            | Request::Close { .. }
            | Request::ClaimSpawn { .. }
            | Request::SpawnSettings
            | Request::Usage
            | Request::SaveSpawnSettings { .. }
            | Request::SaveRoleDefaults { .. }
            | Request::SpawnPreview { .. }
            | Request::Projects
            | Request::ImportAliases
            | Request::ProjectMaster { .. }
            | Request::ProjectStar { .. }
            | Request::CreateIssue { .. }
            | Request::UpdateIssue { .. }
            | Request::MoveIssue { .. }
            | Request::ListIssues { .. }
            | Request::ShowIssue { .. }
            | Request::Issues { .. }
            | Request::Issue { .. }
            | Request::IssueRows { .. }
            | Request::UserMoveIssue { .. }
            | Request::UserCreateRelease { .. }
            | Request::Workflow { .. }
            | Request::WorkflowCheck { .. }
            | Request::UserSaveWorkflow { .. }
            | Request::UserUpdatePlaybook { .. }
            | Request::UserSetProjectGoal { .. }
            | Request::CreateRequirement { .. }
            | Request::UpdateRequirement { .. }
            | Request::ListRequirements { .. }
            | Request::ShowRequirement { .. }
            | Request::Requirements { .. }
            | Request::Requirement { .. }
            | Request::TraceSummary { .. }
            | Request::Trace { .. }
            | Request::TraceRequirements { .. }
            | Request::RequirementsExport { .. }
            | Request::RequirementsImport { .. }
            | Request::UserSaveRequirement { .. }
            | Request::Phones
            | Request::PhoneAccess { .. }
            | Request::PhoneOffer
            | Request::PhoneConfirm { .. }
            | Request::PhoneUnpair { .. }
            | Request::PhoneMode { .. }
            | Request::PhoneSendAsUser { .. }
            | Request::EditMessages { .. }
            | Request::RestartPreview { .. }
            | Request::UserRestart { .. } => {
                anyhow::bail!("Handled outside the message loop")
            }
            // The user removes a waiting message (REQ-035): it is marked
            // refused, so nothing retries it.
            Request::RemoveWaiting {
                session_id,
                message_id,
                queued_id,
            } => {
                let message = self.messages.get(&message_id).context("No such message")?;
                anyhow::ensure!(
                    message.recipient.to_string() == session_id,
                    "That message is not for this session"
                );
                anyhow::ensure!(
                    crate::waiting::removable(&message.delivery, queued_id.is_some()),
                    "That message is no longer waiting"
                );
                self.set_delivery(
                    message_id,
                    Delivery::Refused {
                        reason: "removed by the user".into(),
                    },
                )?;
                Ok(Reply::Waiting {
                    waiting: BTreeMap::new(),
                })
            }
            // The bridge's part of what waits (REQ-032): every message not
            // handed over yet; Control adds Codex's queue and live sessions.
            Request::Waiting => Ok(Reply::Waiting {
                waiting: crate::waiting::unsent(self.messages.values())
                    .into_iter()
                    .map(|(id, items)| (id, crate::waiting::view(items)))
                    .collect(),
            }),
            Request::ChannelPage {
                project,
                kind,
                sessions,
                before,
                limit,
                states,
            } => self.channel_page(&project, kind, &sessions, before, limit, &states),
            Request::SessionPage {
                session_id,
                kind,
                before,
                limit,
                states,
            } => self.session_page(&session_id, kind, before, limit, &states),
            Request::ReadChannel {
                sender,
                project,
                kind,
                session,
                before,
                limit,
            } => self.read_channel(&sender, project, kind, &session, before.as_deref(), limit),
            Request::Messages => {
                let app_server = self.codex_app_server();
                let mut messages: Vec<&Envelope> = self.messages.values().collect();
                // Newest first; within one second by first-seen order (REQ-019),
                // so the cut at 200 is the same on every call.
                messages.sort_by_key(|m| {
                    std::cmp::Reverse((m.created_at, self.first_seen.of(&m.message_id)))
                });
                Ok(Reply::Messages {
                    user: self.user.clone(),
                    messages: messages
                        .into_iter()
                        .take(200)
                        .map(|m| self.message_view(m, app_server))
                        .collect(),
                })
            }
        }
    }
    /// This laptop's user address in a project channel, recorded on first use.
    fn channel_address(&mut self, project: &str) -> Result<SessionId> {
        domain::validate_project(project)?;
        anyhow::ensure!(
            !project.contains('/'),
            "A channel is a project name, not a path"
        );
        let session = Session::in_channel(&self.user, project);
        let id = SessionId::parse(&session.session_id)?;
        if !self.known.contains_key(&session.session_id) {
            self.known.insert(session.session_id.clone(), session);
            store::write_json(&self.config.data.join("sessions.json"), &self.known)?;
        }
        Ok(id)
    }
    /// How the admin page names a party: "you" for this laptop's user, in
    /// direct messages and in channels.
    /// The user's Codex app server is there to take messages out of a
    /// Codex queue (REQ-046).
    fn codex_app_server(&self) -> bool {
        crate::codex_wake::control_socket(&self.config.sources.codex_home).exists()
    }
    /// A message as the admin page shows it; the user's own carry whether
    /// they can be edited or deleted (REQ-046).
    fn message_view(&self, m: &Envelope, app_server: bool) -> MessageView {
        let codex = m.recipient.provider == Provider::Codex;
        MessageView {
            message_id: m.message_id,
            sender: m.sender.clone(),
            sender_label: self.label(&m.sender),
            recipient: m.recipient.clone(),
            recipient_label: self.label(&m.recipient),
            message: m.message.clone(),
            delivery: m.delivery.clone(),
            created_at: m.created_at,
            scheduled: m.scheduled,
            seq: self.first_seen.of(&m.message_id),
            channel: [&m.sender, &m.recipient]
                .iter()
                .find_map(|id| self.known.get(&id.to_string()).and_then(Session::channel))
                .map(str::to_owned),
            version: crate::edit::version(m),
            edited: m.edited,
            change: (m.sender.provider == Provider::User).then(|| {
                let location = crate::edit::location(&m.delivery, codex, app_server);
                crate::edit::change_view(&m.delivery, &location)
            }),
            attachments: self
                .attachments
                .views(&m.attachments.iter().map(|a| a.id).collect::<Vec<_>>()),
        }
    }
    fn label(&self, id: &SessionId) -> String {
        if id == &self.user || self.is_local_user(id) {
            return "you".into();
        }
        self.known
            .get(&id.to_string())
            .map(Session::label)
            .unwrap_or_else(|| id.to_string())
    }
    async fn enqueue_pipeline(
        &mut self,
        project: &Path,
        target: &str,
        message: String,
    ) -> Result<Reply> {
        domain::validate_message(&message)?;
        let recipient = SessionId::parse(target)?;
        anyhow::ensure!(
            matches!(recipient.provider, Provider::Codex | Provider::Claude),
            "Pipeline target must be a native agent"
        );
        let project = crate::project_store::spell(project)?;
        let target = self
            .live
            .iter()
            .find(|s| s.session_id == recipient.to_string())
            .context("Pipeline target is not live")?;
        anyhow::ensure!(
            target.host.is_none()
                && !target.is_subagent()
                && crate::project_store::spell(&target.cwd)? == project,
            "Pipeline target is outside the local project"
        );
        let sender = Session::bridge(&self.user, &project);
        let id = SessionId::parse(&sender.session_id)?;
        self.known.insert(sender.session_id.clone(), sender);
        store::write_json(&self.config.data.join("sessions.json"), &self.known)?;
        self.enqueue(
            id,
            recipient,
            message,
            Some(project.to_string_lossy().into_owned()),
            SendExtras::default(),
        )
        .await
    }
    /// Saves a new message from a local sender and dispatches it.
    async fn enqueue(
        &mut self,
        sender: SessionId,
        recipient: SessionId,
        message: String,
        project: Option<String>,
        extras: SendExtras,
    ) -> Result<Reply> {
        let SendExtras {
            scheduled,
            attachments,
            post,
        } = extras;
        anyhow::ensure!(
            recipient.provider != Provider::Bridge,
            "Bridge notification addresses do not accept messages"
        );
        anyhow::ensure!(sender != recipient, "Send to another session, not yourself");
        anyhow::ensure!(
            !self.involves_subagent(&sender, &recipient),
            "Subagents are managed by their parent sessions and cannot use cross-session messaging"
        );
        anyhow::ensure!(
            self.known
                .get(&sender.to_string())
                .is_some_and(|s| s.host.is_none()),
            "Sender must be a session on this laptop"
        );
        anyhow::ensure!(
            self.known.contains_key(&recipient.to_string()),
            "Recipient session is unknown; use list_sessions first"
        );
        if let Some(project) = &project {
            anyhow::ensure!(
                self.known
                    .get(&recipient.to_string())
                    .is_some_and(|s| s.matches_project(project)),
                "Recipient does not match project filter: {project}"
            );
        }
        let id = Uuid::new_v4();
        let envelope = Envelope {
            message_id: id,
            sender,
            recipient,
            message,
            project,
            delivery: Delivery::Pending {
                reason: "Waiting for destination".into(),
            },
            created_at: now()?,
            scheduled,
            edited: false,
            previous: Vec::new(),
            codex_item: None,
            codex_store: None,
            post,
            attachments,
        };
        // Bound before the message is saved, so no failure after the save
        // frees images a saved message names; a failed save leaves a bound
        // record that retention removes (REQ-051).
        let images: Vec<Uuid> = envelope.attachments.iter().map(|a| a.id).collect();
        self.attachments.bind(&images, &[id])?;
        self.store.save(&envelope)?;
        self.first_seen.note(id);
        self.messages.insert(id, envelope);
        self.index_message(id);
        self.dispatch(id).await?;
        let mut receipt: crate::protocol::Receipt =
            self.messages.get(&id).context("Missing receipt")?.into();
        // What a local recipient waits for now (REQ-042); not saved.
        receipt.recipient_waiting = self
            .live
            .iter()
            .find(|s| s.host.is_none() && s.session_id == receipt.recipient.to_string())
            .and_then(|s| s.waiting_for.clone());
        Ok(Reply::Receipt { receipt })
    }
    /// The refusal of message `id`, whose local recipient has ended
    /// (REQ-038): it names the live sessions in the message's scope that
    /// hold the recipient's name now (A-1), decided once, here.
    fn ended(&self, id: Uuid) -> Result<Delivery> {
        let message = self.messages.get(&id).context("Unknown message")?;
        let recipient = message.recipient.to_string();
        let known = self.known.get(&recipient);
        let name = known.map_or_else(|| recipient.clone(), |s| s.name.clone());
        let successors =
            discovery::successors(&recipient, known, message.project.as_deref(), &self.live);
        Ok(domain::to_ended_session(&name, &successors))
    }
    /// A paused message whose local session ended is refused like a
    /// pending one (REQ-038, REQ-046): it never waits for a session that is
    /// gone. Only once its agent was read (REQ-015 A-1 F-2).
    fn refuse_paused_for_ended(&mut self) -> Result<()> {
        let ended: Vec<(Uuid, String)> = self
            .messages
            .values()
            .filter(|m| {
                m.delivery == Delivery::Paused
                    && m.recipient.provider != Provider::User
                    && self.discovered.has(&m.recipient.provider)
            })
            .filter_map(|m| {
                let recipient = m.recipient.to_string();
                let known = self.known.get(&recipient);
                let local = known.is_none_or(|s| s.host.is_none());
                let live = self.live.iter().any(|s| s.session_id == recipient);
                let away = self.restarting.contains_key(&recipient)
                    || self.away_after_restart.contains(&recipient);
                (local && !live && !away).then(|| {
                    (
                        m.message_id,
                        known.map_or_else(|| recipient.clone(), |s| s.name.clone()),
                    )
                })
            })
            .collect();
        for (id, _) in ended {
            let refused = self.ended(id)?;
            self.set_delivery(id, refused)?;
        }
        Ok(())
    }
    async fn dispatch(&mut self, id: Uuid) -> Result<()> {
        let message = self.messages.get(&id).context("Unknown message")?.clone();
        // The user is editing it (REQ-046): nothing is sent until save or cancel.
        if message.delivery == Delivery::Paused {
            return Ok(());
        }
        if self.involves_subagent(&message.sender, &message.recipient) {
            return self.set_delivery(
                id,
                Delivery::Refused {
                    reason: "Subagents are managed by their parent sessions".into(),
                },
            );
        }
        if let Some(host) = self
            .known
            .get(&message.recipient.to_string())
            .and_then(|s| s.host.clone())
        {
            return self.forward(id, host);
        }
        if message.recipient.provider == Provider::User {
            // The user's inbox is the admin page, which reads the store.
            return self.set_delivery(
                id,
                if self.is_local_user(&message.recipient) {
                    Delivery::Delivered
                } else {
                    Delivery::Refused {
                        reason: "Unknown user address".into(),
                    }
                },
            );
        }
        // A session being restarted is away, not ended (REQ-049 M-1): its
        // messages wait for it, also while its old process is still listed.
        // The deadline requests a discovery decision; it does not prove that
        // the thread ended while that discovery is still in flight.
        if let Some((name, _, _)) = self.restarting.get(&message.recipient.to_string()) {
            let reason = format!("{name} is restarting");
            return self.set_delivery(id, Delivery::Pending { reason });
        }
        // A Codex session of the app server whose restart did not come back
        // is away, not ended: its messages wait (#82, root's decision). It
        // waits until a successful retry, close, or thread unload; an unload
        // then follows the ended-session rule (REQ-038).
        if self
            .away_after_restart
            .contains(&message.recipient.to_string())
            && let Some((name, _)) = self.restart_failed.get(&message.recipient.to_string())
        {
            let reason = format!("{name} did not come back from its restart");
            return self.set_delivery(id, Delivery::Pending { reason });
        }
        let Some(target) = self
            .live
            .iter()
            .find(|s| s.session_id == message.recipient.to_string())
            .cloned()
        else {
            if !self.discovered.has(&message.recipient.provider) {
                // Not known yet whether it ended: the message stays pending
                // and the next retry, after its agent was read, decides.
                return Ok(());
            }
            // A local session that is not live has ended (REQ-038).
            let refused = self.ended(id)?;
            return self.set_delivery(id, refused);
        };
        if let Some(project) = &message.project
            && (domain::validate_project(project).is_err() || !target.matches_project(project))
        {
            return self.set_delivery(
                id,
                Delivery::Refused {
                    reason: format!("Recipient no longer matches project filter: {project}"),
                },
            );
        }
        let sender = self
            .known
            .get(&message.sender.to_string())
            .context("Missing sender metadata")?
            .clone();
        let text = transport::render_message(&message, &sender)?;
        let route = if let Some(socket) = &target.socket {
            let directory = socket.parent().context("Socket has no parent")?;
            let hash = Uuid::new_v5(&Uuid::NAMESPACE_URL, message.sender.to_string().as_bytes())
                .simple()
                .to_string();
            let native_return = self.native_peers.socket(&sender.session_id);
            let route = Route {
                socket: native_return
                    .clone()
                    .unwrap_or_else(|| directory.join(format!("{}.sock", &hash[..16]))),
                recipient: message.sender.clone(),
            };
            if native_return.is_none() {
                self.store.save_route(&route)?;
                self.bind_route(route.clone()).await?;
            }
            Some(route)
        } else {
            None
        };
        #[cfg(unix)]
        let codex_attempt = if message.recipient.provider == Provider::Codex {
            let attempt = crate::store::CodexAttempt {
                thread: message.recipient.id,
                socket: crate::codex_wake::control_socket(&self.config.sources.codex_home),
                client_id: Uuid::new_v4(),
                text: text.clone(),
                receipt: None,
                tracked: true,
            };
            self.store.save_codex_attempt(id, &attempt)?;
            Some(attempt)
        } else {
            None
        };
        self.set_delivery(id, Delivery::Dispatching)?;
        let delivery = match message.recipient.provider {
            Provider::Codex => {
                #[cfg(unix)]
                let (delivery, item) = {
                    let mut attempt = codex_attempt.context("Missing Codex attempt")?;
                    match crate::codex_wake::submit(
                        &attempt.socket,
                        &attempt.thread,
                        &attempt.client_id,
                        &attempt.text,
                    )
                    .await
                    {
                        crate::codex_wake::Submit::BeforeSend => {
                            attempt.tracked = false;
                            self.store.save_codex_attempt(id, &attempt)?;
                            crate::codex_sessions::queue_item(
                                &self.config.codex,
                                &self.config.sources.codex_home,
                                &message.recipient.id.to_string(),
                                &text,
                                message.sender.provider == Provider::User,
                            )
                            .await
                        }
                        crate::codex_wake::Submit::Outcome(delivery, item) => {
                            if message.sender.provider == Provider::User
                                && let Some(item) = &item
                            {
                                let home = self.config.sources.codex_home.clone();
                                let thread = attempt.thread;
                                let item = item.clone();
                                self.tasks.spawn(async move {
                                    crate::codex_sessions::start_queued(&home, &thread, &item)
                                        .await;
                                    Ok(())
                                });
                            }
                            (delivery, item)
                        }
                    }
                };
                #[cfg(not(unix))]
                let (delivery, item) = crate::codex_sessions::queue_item(
                    &self.config.codex,
                    &self.config.sources.codex_home,
                    &message.recipient.id.to_string(),
                    &text,
                    message.sender.provider == Provider::User,
                )
                .await;
                // The store the item went into (REQ-032 A-1 C-1): its absence
                // counts only there.
                let store = match &item {
                    Some(_) => crate::codex_queue::newest_store(&self.config.sources.codex_home)
                        .await
                        .ok()
                        .flatten()
                        .map(|(store, _, _)| store),
                    None => None,
                };
                // Saved with the delivery below (REQ-046: take it out to edit).
                if let Some(envelope) = self.messages.get_mut(&id) {
                    envelope.codex_item = item;
                    envelope.codex_store = store;
                }
                delivery
            }
            Provider::Claude => {
                transport::send_claude(
                    target.socket.as_deref().context("Claude has no socket")?,
                    &route.context("Claude has no return route")?.socket,
                    &message,
                    text,
                )
                .await
            }
            Provider::User | Provider::Bridge => Delivery::Refused {
                reason: "This address has no native session inbox".into(),
            },
        };
        self.set_delivery(id, delivery)
    }
    fn set_delivery(&mut self, id: Uuid, delivery: Delivery) -> Result<()> {
        let current = self.messages.get(&id).context("Unknown message receipt")?;
        if current.delivery == delivery {
            return Ok(());
        }
        let mut updated = current.clone();
        updated.delivery = delivery;
        self.store.save(&updated)?;
        let reportable = matches!(
            updated.delivery,
            Delivery::Queued
                | Delivery::Delivered
                | Delivery::Held { .. }
                | Delivery::Refused { .. }
                | Delivery::Uncertain { .. }
        );
        if reportable
            && let Some(host) = self
                .known
                .get(&updated.sender.to_string())
                .and_then(|s| s.host.clone())
        {
            let (lan, delivery) = (self.lan.clone(), updated.delivery.clone());
            self.tasks.spawn(async move {
                lan.push_status(&host, id, delivery)
                    .await
                    .with_context(|| format!("Status of {id} not reported to {host}"))
            });
        }
        self.messages.insert(id, updated);
        Ok(())
    }
    /// This laptop's user address or one of its channel addresses.
    fn is_local_user(&self, id: &SessionId) -> bool {
        id.provider == Provider::User
            && self
                .known
                .get(&id.to_string())
                .is_some_and(|s| s.agent == Provider::User && s.host.is_none())
    }
    fn involves_subagent(&self, sender: &SessionId, recipient: &SessionId) -> bool {
        [sender, recipient].iter().any(|id| {
            self.known
                .get(&id.to_string())
                .is_some_and(Session::is_subagent)
        })
    }
    async fn bind_route(&mut self, route: Route) -> Result<()> {
        if self.bound.contains(&route.socket) {
            return Ok(());
        }
        store::ensure_private_dir(route.socket.parent().context("No reply socket directory")?)?;
        platform::remove_stale_endpoint(&route.socket)?;
        let mut listener = platform::Listener::bind(&route.socket)?;
        self.bound.insert(route.socket.clone());
        let peers = self.peers.clone();
        self.listeners.spawn(async move {
            loop {
                let mut stream = listener.accept().await?;
                let frame = async {
                    transport::verify_peer(&stream)?;
                    transport::read_frame::<PeerFrame>(&mut stream).await
                }
                .await;
                match frame {
                    Ok(frame) => peers.send((route.clone(), Box::new(frame))).await?,
                    Err(e) => eprintln!("Reply frame rejected: {e:#}"),
                }
            }
        });
        Ok(())
    }
    async fn handle_peer(&mut self, route: Route, frame: PeerFrame) -> Result<()> {
        let from = frame
            .from
            .as_deref()
            .and_then(|v| v.strip_prefix("uds:"))
            .context("Missing peer return address")?;
        let sender = self
            .live
            .iter()
            .find(|s| s.agent == Provider::Claude && s.socket.as_deref() == Some(Path::new(from)))
            .context("Reply is not from a known live Claude session")?
            .clone();
        if frame.kind == "control" {
            anyhow::ensure!(
                frame.action.as_deref() == Some("peer_message_status"),
                "Unsupported peer control action"
            );
            let id = Uuid::parse_str(
                frame
                    .orig_msg_id
                    .as_deref()
                    .context("Uncorrelated peer status")?,
            )?;
            let original = self
                .messages
                .get(&id)
                .context("Unknown status correlation")?;
            anyhow::ensure!(
                original.sender == route.recipient
                    && original.recipient.to_string() == sender.session_id,
                "Status route mismatch"
            );
            let reason = frame
                .reason
                .unwrap_or_else(|| "Claude inbound policy".into());
            let delivery = match frame.status.as_deref() {
                Some("held") => Delivery::Held { reason },
                Some("delivered") => Delivery::Delivered,
                Some("refused" | "denied" | "expired" | "dropped") => Delivery::Refused { reason },
                _ => anyhow::bail!("Unsupported peer delivery status"),
            };
            self.set_delivery(id, delivery)?;
            return Ok(());
        }
        anyhow::ensure!(
            route.recipient.provider != Provider::Bridge,
            "Bridge notification addresses do not accept replies"
        );
        anyhow::ensure!(frame.kind == "user", "Unsupported peer message type");
        let message = frame
            .message
            .context("Peer message has no content")?
            .content;
        domain::validate_message(&message)?;
        let id = match frame.msg_id.or(frame.uuid) {
            Some(id) => Uuid::parse_str(&id)?,
            None => Uuid::new_v4(),
        };
        let sender = SessionId::parse(&sender.session_id)?;
        if let Some(existing) = self.messages.get(&id) {
            anyhow::ensure!(
                existing.sender == sender
                    && existing.recipient == route.recipient
                    && existing.message == message,
                "Duplicate message ID with different content"
            );
            return Ok(());
        }
        let envelope = Envelope {
            message_id: id,
            sender,
            recipient: route.recipient,
            message,
            project: None,
            delivery: Delivery::Pending {
                reason: "Reply awaits destination".into(),
            },
            created_at: now()?,
            scheduled: false,
            edited: false,
            previous: Vec::new(),
            codex_item: None,
            codex_store: None,
            post: None,
            attachments: Vec::new(),
        };
        self.store.save(&envelope)?;
        self.first_seen.note(id);
        self.messages.insert(id, envelope);
        self.index_message(id);
        self.dispatch(id).await
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;

    /* REQ-004, REQ-032: A superseded or handed-over snapshot cannot delete
    a later A -> B -> A attempt, even if its queue id and text are reused. */
    #[test]
    fn cleanup_requires_current_attempt_even_for_untracked_cli() {
        let thread = Uuid::new_v4();
        let old = Uuid::new_v4();
        let current = Uuid::new_v4();
        let attempt = crate::store::CodexAttempt {
            thread,
            socket: "/tmp/socket".into(),
            client_id: current,
            tracked: false,
            text: "same input".into(),
            receipt: None,
        };
        assert!(!cleanup_attempt_matches(Some(&attempt), thread, Some(old)));
        assert!(!cleanup_attempt_matches(Some(&attempt), thread, None));
        assert!(cleanup_attempt_matches(
            Some(&attempt),
            thread,
            Some(current)
        ));
        assert!(cleanup_attempt_matches(None, thread, None));
    }

    /* REQ-004, REQ-032: A stale receipt cannot authorize a new attempt,
    even when an edited message returns to the same content and queue id. */
    #[test]
    fn stale_receipt_never_authorizes_current_attempt() {
        let thread = Uuid::new_v4();
        let old_client = Uuid::new_v4();
        let new_client = Uuid::new_v4();
        let attempt = crate::store::CodexAttempt {
            thread,
            socket: "/tmp/socket".into(),
            client_id: new_client,
            tracked: true,
            text: "same input".into(),
            receipt: None,
        };
        assert!(!receipt_attempt_matches(
            &attempt,
            thread,
            old_client,
            Some("q"),
            Some("q")
        ));
        assert!(!receipt_attempt_matches(
            &attempt,
            thread,
            new_client,
            Some("old"),
            Some("new")
        ));
        assert!(receipt_attempt_matches(
            &attempt,
            thread,
            new_client,
            Some("q"),
            Some("q")
        ));
    }
}
