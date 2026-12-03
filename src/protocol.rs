use crate::{discovery::Session, store::Envelope};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    pub message_id: uuid::Uuid,
    pub sender: crate::domain::SessionId,
    pub recipient: crate::domain::SessionId,
    pub delivery: crate::domain::Delivery,
    pub created_at: u64,
    /// What the recipient waited for from its user when this was sent, only
    /// in the send's own answer; never saved with the message (REQ-042).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient_waiting: Option<String>,
}
impl From<&Envelope> for Receipt {
    fn from(e: &Envelope) -> Self {
        Self {
            message_id: e.message_id,
            sender: e.sender.clone(),
            recipient: e.recipient.clone(),
            delivery: e.delivery.clone(),
            created_at: e.created_at,
            recipient_waiting: None,
        }
    }
}

/// A message with its text and readable parties, for the admin page (REQ-019).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageView {
    pub message_id: uuid::Uuid,
    pub sender: crate::domain::SessionId,
    pub sender_label: String,
    pub recipient: crate::domain::SessionId,
    pub recipient_label: String,
    pub message: String,
    pub delivery: crate::domain::Delivery,
    pub created_at: u64,
    /// The project channel the message belongs to (REQ-020).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Posted by one of the user's schedules (REQ-025).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scheduled: bool,
    /// Position in this bridge's history, first seen first (REQ-019): orders
    /// messages within one second.
    #[serde(default)]
    pub seq: u64,
    /// What a change must carry: any change of state or text makes it
    /// stale (REQ-046).
    #[serde(default)]
    pub version: String,
    /// The user changed the text after sending it (REQ-046).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    /// For the user's own messages: whether it can be edited or deleted,
    /// or why not (REQ-046).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<crate::edit::ChangeView>,
    /// The user's images, for thumbnails (REQ-051); never their paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::attachments::Attachment>,
}

/// One copy of a message to change, with the version the page showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditItem {
    pub message_id: uuid::Uuid,
    pub version: String,
}
/// What became of one copy: it changed (its new view), or why it cannot.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditedCopy {
    pub message_id: uuid::Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<MessageView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A remote host and its tunnel: "connected", "connecting", "down: <why>",
/// or "networking off" (REQ-027).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteView {
    pub host: String,
    pub remote_port: u16,
    pub local_port: u16,
    pub back_port: u16,
    pub state: String,
}

/// A schedule and whether the crontab runs it (REQ-025).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduleView {
    #[serde(flatten)]
    pub schedule: crate::schedule::Schedule,
    pub installed: bool,
    /// What its last run did (REQ-025).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<LastRunView>,
}

/// A schedule's last run: when, and one line on what it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastRunView {
    pub at: u64,
    pub summary: String,
}

/// Settings of a project channel (REQ-024).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSettings {
    /// Session name that receives posts without a mention.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_recipient: Option<String>,
    /// The project's master chosen by the user (REQ-030), by session name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    /// That master's session: only this session receives decisions (REQ-034).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_session: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Health,
    List {
        sender: Option<String>,
        project: Option<String>,
    },
    Send {
        sender: String,
        session_id: String,
        message: String,
        project: Option<String>,
    },
    Status,
    NativePeer {
        recipient: String,
        frame: Box<crate::transport::PeerFrame>,
    },
    /// Switch networking; a port or name left out keeps the saved one.
    Network {
        enabled: bool,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        name: Option<String>,
        /// Listen on 127.0.0.1 only (for SSH tunnels); left out keeps the saved choice.
        #[serde(default)]
        local_only: Option<bool>,
    },
    /// This bridge's network state, other bridges, and pairing.
    Lan,
    /// Ask a discovered bridge (name, key prefix or ip:port) to show a code.
    Pair {
        host: String,
    },
    /// Try the code shown on the other laptop.
    PairCode {
        id: uuid::Uuid,
        code: String,
    },
    Unpair {
        host: String,
    },
    /// The address of the local setup page.
    Admin,
    /// Recent messages with their text, newest first.
    Messages,
    /// A message from the user to a session; accepted from the admin page only.
    /// With `channel`, it is posted in that project's channel (REQ-020).
    UserSend {
        session_id: String,
        message: String,
        #[serde(default)]
        channel: Option<String>,
        #[serde(default)]
        scheduled: bool,
        /// Attach the team table of the session's project (REQ-031).
        #[serde(default)]
        team_report: bool,
        /// Finished uploads of the same client to attach (REQ-051).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<uuid::Uuid>,
        /// The claimed images, set by the daemon only: never read from or
        /// written to the wire.
        #[serde(skip)]
        attached: Vec<crate::attachments::Attached>,
        /// The channel post this copy belongs to (#42), set by the daemon
        /// only.
        #[serde(skip)]
        post: Option<uuid::Uuid>,
    },
    /// Stop this bridge (control socket only; REQ-022).
    Shutdown,
    /// Settings of every channel that has any.
    Channels,
    /// Scheduled posts and the user's other crontab lines (REQ-025).
    Schedules,
    /// Add (no id) or change a schedule; admin page only.
    SaveSchedule {
        #[serde(default)]
        id: Option<uuid::Uuid>,
        cron: String,
        project: String,
        #[serde(default)]
        to: Option<String>,
        message: String,
        /// Attach the team table to each post (REQ-031).
        #[serde(default)]
        team_report: bool,
    },
    /// Remove a schedule and its crontab line; admin page only.
    DeleteSchedule {
        id: uuid::Uuid,
    },
    /// Post a schedule's message now (cron runs this).
    RunSchedule {
        id: uuid::Uuid,
    },
    /// Roles and which session holds which (REQ-026).
    Roles,
    /// Remote hosts reached over SSH and their tunnels (REQ-027).
    Remotes,
    /// Reach the bridge on `host` (an SSH destination) through an SSH tunnel;
    /// `port` is its port on that host's loopback (default 47820).
    AddRemote {
        host: String,
        #[serde(default)]
        port: Option<u16>,
    },
    RemoveRemote {
        host: String,
    },
    /// Add a role, or change `previous`; admin page only.
    SaveRole {
        name: String,
        prompt: String,
        #[serde(default)]
        previous: Option<String>,
        /// The version of the role's file the editor started from
        /// (REQ-037): the save is refused if the file changed since.
        #[serde(default)]
        version: Option<String>,
    },
    /// Show the roles folder in the file manager; admin page only.
    OpenRolesFolder,
    /// Remove a role and its assignments; admin page only.
    DeleteRole {
        name: String,
    },
    /// Give a session a role (its prompt is sent once) or none; admin page only.
    AssignRole {
        session_id: String,
        #[serde(default)]
        role: Option<String>,
    },
    /// Set or clear (`name: null`) a channel's default recipient; admin page only.
    ChannelDefault {
        project: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// A post in a project's channel to the sessions it mentions
    /// (`@channel`, `@name`); accepted from the admin page only.
    ChannelSend {
        project: String,
        message: String,
        /// Attach the project's team table (REQ-031).
        #[serde(default)]
        team_report: bool,
        /// Finished uploads of the same client to attach (REQ-051).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<uuid::Uuid>,
        /// The claimed images, set by the daemon only.
        #[serde(skip)]
        attached: Vec<crate::attachments::Attached>,
    },
    /// A page of a project's channel (REQ-020 A-1, #42): admin page and
    /// phone only. Without `before`, the newest page; `states` asks the
    /// current delivery of lines already shown.
    ChannelPage {
        project: String,
        #[serde(default)]
        kind: crate::channel::Kind,
        #[serde(default)]
        sessions: Vec<String>,
        #[serde(default)]
        before: Option<uuid::Uuid>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        states: Vec<uuid::Uuid>,
    },
    /// A session's whole conversation (REQ-020 A-1 M-20): admin page and
    /// phone only; paged and refreshed as `ChannelPage`.
    SessionPage {
        session_id: String,
        #[serde(default)]
        kind: crate::channel::StreamKind,
        #[serde(default)]
        before: Option<uuid::Uuid>,
        #[serde(default)]
        limit: Option<usize>,
        #[serde(default)]
        states: Vec<uuid::Uuid>,
    },
    /// A session reads a project's channel (M-11): its own project unless
    /// one is named; read only.
    ReadChannel {
        sender: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        kind: crate::channel::Kind,
        #[serde(default)]
        session: Vec<String>,
        #[serde(default)]
        before: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Begin an image upload (REQ-051), admin page and phone only; a begin
    /// repeated with the same `client_id` answers the same upload.
    AttachmentBegin {
        name: String,
        mime: String,
        size: u64,
        sha256: String,
        #[serde(default)]
        client_id: Option<uuid::Uuid>,
    },
    /// One chunk of an upload: standard padded base64.
    AttachmentChunk {
        upload_id: uuid::Uuid,
        index: u64,
        data: String,
    },
    /// Check, re-encode and store an upload.
    AttachmentFinish {
        upload_id: uuid::Uuid,
    },
    /// Drop an unfinished upload of the same client.
    AttachmentCancel {
        upload_id: uuid::Uuid,
    },
    /// An image's thumbnail.
    AttachmentThumb {
        id: uuid::Uuid,
    },
    /// One chunk of a stored image.
    AttachmentRead {
        id: uuid::Uuid,
        index: u64,
    },
    /// The space stored images take; admin page only.
    AttachmentsUsage,
    /// Delete every stored image; admin page only (R-2).
    AttachmentsDeleteAll,
    /// Start a session with a role in a terminal window (REQ-028). Without
    /// `sender` it is the user's (admin page, CLI); a session (MCP) must hold
    /// root, and starts in its own project. `project` is a project name or
    /// an absolute directory. Without `agent`, the role's default agent;
    /// `model` and `effort` override the role's defaults (REQ-045).
    Spawn {
        #[serde(default)]
        sender: Option<String>,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        agent: Option<crate::spawn::Agent>,
        role: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        /// The user's own instructions for the new session, added to its
        /// first prompt (REQ-034); the user only, never a session.
        #[serde(default)]
        note: Option<String>,
    },
    /// End a local session's process; the same rules as `Spawn`.
    Close {
        #[serde(default)]
        sender: Option<String>,
        session_id: String,
    },
    /// A launched terminal claims what it starts (control socket only).
    ClaimSpawn {
        token: uuid::Uuid,
        pid: u32,
    },
    /// Short project names and the terminal for new sessions.
    SpawnSettings,
    /// Fill the run settings from the user's zsh aliases; admin page only.
    ImportAliases,
    /// This laptop's projects and their masters (REQ-030).
    Projects,
    /// What waits for each local session (REQ-032).
    Waiting,
    /// What restarting a session would run, or why it cannot (REQ-049);
    /// admin page only.
    /// Values not given are the launch record's.
    RestartPreview {
        session_id: String,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        flags: Option<String>,
        #[serde(default)]
        resend: Option<bool>,
        #[serde(default)]
        prompt: Option<String>,
    },
    /// Restart a session the bridge started, resuming the same session id
    /// (REQ-049); admin page only. `pid` is the process the dialog showed: a
    /// changed one is a conflict.
    UserRestart {
        session_id: String,
        pid: u32,
        role: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        flags: String,
        #[serde(default)]
        resend: bool,
        #[serde(default)]
        prompt: Option<String>,
    },
    /// Edit or delete the user's unread messages (REQ-046), admin page only:
    /// all copies of one post at once; `text` for `save`. A stale version
    /// of any copy changes nothing (conflict).
    EditMessages {
        op: crate::edit::Op,
        items: Vec<EditItem>,
        #[serde(default)]
        text: Option<String>,
    },
    /// Remove a waiting bridge message (REQ-035); admin page only. With
    /// `queued_id`, it is first taken out of Codex's queue.
    RemoveWaiting {
        session_id: String,
        message_id: uuid::Uuid,
        #[serde(default)]
        queued_id: Option<String>,
    },
    /// Choose (by a live session's name) or clear a project's master; admin page only.
    ProjectMaster {
        project: String,
        #[serde(default)]
        name: Option<String>,
    },
    /// Star or unstar a project by its absolute folder, listed or not
    /// (REQ-040); admin page only. Replies as `Projects`.
    ProjectStar {
        dir: std::path::PathBuf,
        starred: bool,
    },
    /// Issues (REQ-043): a session on this laptop writes and reads the
    /// issues of its own project (its working directory); `sender` is the
    /// calling session, never the user. An empty session name or
    /// `waits_for: 0` in an update clears that field.
    CreateIssue {
        sender: String,
        title: String,
        #[serde(default)]
        criteria: Vec<String>,
        #[serde(default)]
        assigned: Option<String>,
        #[serde(default)]
        next_step: String,
        #[serde(default)]
        blocker: String,
        #[serde(default)]
        waits_for: Option<u32>,
        #[serde(default)]
        requirements: Vec<String>,
        #[serde(default)]
        priority: Option<i64>,
        #[serde(default)]
        note: String,
        /// `issue` (the default) or `release` (REQ-052).
        #[serde(default)]
        kind: Option<String>,
        /// A release card's version (REQ-052).
        #[serde(default)]
        version: Option<String>,
        /// The planning release to link to (REQ-052).
        #[serde(default)]
        release: Option<String>,
    },
    UpdateIssue {
        sender: String,
        number: u32,
        #[serde(default)]
        playbook: Option<crate::delivery::Operation>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        criteria: Option<Vec<String>>,
        #[serde(default)]
        assigned: Option<String>,
        #[serde(default)]
        next_step: Option<String>,
        #[serde(default)]
        blocker: Option<String>,
        #[serde(default)]
        waits_for: Option<u32>,
        #[serde(default)]
        requirements: Option<Vec<String>>,
        #[serde(default)]
        priority: Option<i64>,
        #[serde(default)]
        note: String,
        /// A release version to link to; "" unlinks (REQ-052).
        #[serde(default)]
        release: Option<String>,
    },
    MoveIssue {
        sender: String,
        number: u32,
        to: String,
        note: String,
        /// "pass" or "not_pass".
        #[serde(default)]
        result: Option<String>,
        #[serde(default)]
        evidence: String,
        #[serde(default)]
        commit: String,
    },
    ListIssues {
        sender: String,
        #[serde(default)]
        state: Option<String>,
        #[serde(default)]
        assigned: Option<String>,
        #[serde(default)]
        blocked: Option<bool>,
        #[serde(default)]
        include_closed: bool,
        /// Ranked search words (BM25).
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
        /// `issue` or `release` (REQ-052).
        #[serde(default)]
        kind: Option<String>,
        /// Only the issues linked to this release version (REQ-052).
        #[serde(default)]
        release: Option<String>,
    },
    ShowIssue {
        sender: String,
        number: u32,
    },
    /// The Issues tab's board of a project (by folder); admin page.
    Issues {
        project: std::path::PathBuf,
        #[serde(default)]
        include_closed: bool,
        /// Only the cards linked to this release version (REQ-052).
        #[serde(default)]
        release: Option<String>,
    },
    /// One issue with its history; admin page.
    Issue {
        project: std::path::PathBuf,
        number: u32,
    },
    /// The Issues tab's List (REQ-043 A-1): one page of a project's issues,
    /// closed ones included, narrowed and ordered as the page asks; admin
    /// page only.
    IssueRows {
        project: std::path::PathBuf,
        /// Ranked search words (BM25), as `list_issues` takes them.
        #[serde(default)]
        query: Option<String>,
        /// Any of these state ids; none: every state.
        #[serde(default)]
        state: Vec<String>,
        /// A session name, or "-" for issues without an assigned.
        #[serde(default)]
        assigned: Option<String>,
        /// Issues that link this requirement id.
        #[serde(default)]
        requirement: Option<String>,
        /// A release version, or "-" for issues without one (REQ-052).
        #[serde(default)]
        release: Option<String>,
        #[serde(default)]
        sort: Option<crate::issues::rows::Sort>,
        /// From 0, of 100 rows each.
        #[serde(default)]
        page: usize,
    },
    /// The user moves a card (admin page only); a stale `version` is a
    /// conflict.
    UserMoveIssue {
        project: std::path::PathBuf,
        number: u32,
        version: usize,
        to: String,
        note: String,
        #[serde(default)]
        result: Option<String>,
        #[serde(default)]
        evidence: String,
        #[serde(default)]
        commit: String,
        /// Assignees set with the move, in the same change (REQ-048 A-1).
        #[serde(
            default,
            skip_serializing_if = "crate::issues::fields::Assignees::is_empty"
        )]
        assign: crate::issues::fields::Assignees,
    },
    /// The user creates a release card in `planning` (REQ-052; admin page
    /// only).
    UserCreateRelease {
        project: std::path::PathBuf,
        version: String,
        title: String,
        #[serde(default)]
        criteria: Vec<String>,
        #[serde(default)]
        note: String,
    },
    /// Authenticated admin playbook operations; never available to agent callers.
    UserUpdatePlaybook {
        project: std::path::PathBuf,
        number: u32,
        operation: crate::delivery::Operation,
        note: String,
    },
    /// A project's issue workflow with its version (REQ-048); admin page.
    Workflow {
        project: std::path::PathBuf,
    },
    /// What saving `workflow` would do, without saving; admin page.
    WorkflowCheck {
        project: std::path::PathBuf,
        workflow: crate::workflow::Workflow,
        /// A removed state that holds issues to the state they move to.
        #[serde(default)]
        moves: std::collections::BTreeMap<crate::workflow::StateId, crate::workflow::StateId>,
    },
    /// The user saves a project's workflow (admin page only); a stale
    /// `version` is a conflict.
    UserSaveWorkflow {
        project: std::path::PathBuf,
        version: u64,
        workflow: crate::workflow::Workflow,
        #[serde(default)]
        moves: std::collections::BTreeMap<crate::workflow::StateId, crate::workflow::StateId>,
    },
    /// The user sets (`Some`) or clears (`None`) a project's goal (REQ-043
    /// A-2 W-10); admin page only.
    UserSetProjectGoal {
        project: std::path::PathBuf,
        #[serde(default)]
        goal: Option<String>,
    },
    /// Requirements (REQ-044): a session on this laptop reads the
    /// requirements of its own project (its working directory); creating
    /// and updating need the `requirements` or root role. `sender` is the
    /// calling session, never the user.
    CreateRequirement {
        sender: String,
        text: String,
        /// "high" (the default) or "low".
        #[serde(default)]
        level: Option<String>,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        derived: bool,
        /// "draft" (the default), "approved" or "deprecated".
        #[serde(default)]
        status: Option<String>,
        /// Any of "test" (the default), "review", "analysis".
        #[serde(default)]
        verification: Option<Vec<String>>,
        /// Issues of the project to link (A-1, AC-29): all checked before
        /// anything is written, then linked on the issues.
        #[serde(default)]
        issues: Vec<u32>,
        #[serde(default)]
        note: String,
    },
    /// An empty `parent` clears it. `add_issues` and `remove_issues` link
    /// or unlink issues of the project, written on the issues.
    UpdateRequirement {
        sender: String,
        id: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        level: Option<String>,
        #[serde(default)]
        parent: Option<String>,
        #[serde(default)]
        derived: Option<bool>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        verification: Option<Vec<String>>,
        #[serde(default)]
        add_issues: Vec<u32>,
        #[serde(default)]
        remove_issues: Vec<u32>,
        #[serde(default)]
        note: String,
    },
    ListRequirements {
        sender: String,
        #[serde(default)]
        level: Option<String>,
        #[serde(default)]
        status: Option<String>,
        /// Only requirements with a trace gap.
        #[serde(default)]
        gaps: bool,
        /// Ranked search words (BM25).
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    ShowRequirement {
        sender: String,
        id: String,
    },
    /// The Requirements tab's list of a project (by folder); admin page.
    Requirements {
        project: std::path::PathBuf,
        #[serde(default)]
        level: Option<String>,
        #[serde(default)]
        status: Option<String>,
        /// Only that trace gap ("G-1".."G-9").
        #[serde(default)]
        gap: Option<String>,
        #[serde(default)]
        gaps: bool,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// One requirement with its history; admin page.
    Requirement {
        project: std::path::PathBuf,
        id: String,
    },
    /// The trace summary on top of the Requirements tab; admin page.
    TraceSummary {
        project: std::path::PathBuf,
    },
    /// `session-bridge trace` (REQ-044): the report of the project in
    /// `project` (the command's directory), as of now; control socket.
    Trace {
        project: std::path::PathBuf,
        /// "text" (the default), "md" or "csv".
        #[serde(default)]
        format: Option<String>,
    },
    /// `session-bridge requirements export` (REQ-044): the register text of
    /// the project in `project`; the command writes any file; control socket.
    RequirementsExport {
        project: std::path::PathBuf,
    },
    /// `session-bridge requirements import <file>`: the register `text` read
    /// by the command from `file` (as typed, for the history) into the
    /// project in `project`, which must have no requirements; control socket.
    RequirementsImport {
        project: std::path::PathBuf,
        file: String,
        text: String,
    },
    /// The `trace_requirements` tool: the report of the calling session's
    /// own project.
    TraceRequirements {
        sender: String,
        #[serde(default)]
        format: Option<String>,
    },
    /// The user creates (`id` null) or edits a requirement (admin page
    /// only): every editable field, a full replace; a stale `version` is a
    /// conflict.
    UserSaveRequirement {
        project: std::path::PathBuf,
        id: Option<String>,
        version: Option<usize>,
        text: String,
        level: String,
        parent: Option<String>,
        derived: bool,
        status: String,
        verification: Vec<String>,
        /// A new requirement only: issues of the project to link (AC-29).
        #[serde(default)]
        issues: Vec<u32>,
        #[serde(default)]
        note: String,
    },
    /// CPU, memory and disk of this laptop and paired bridges, and of each
    /// local session's process (REQ-029).
    Usage,
    /// Replace a role's start defaults (REQ-045): its agent and per agent a
    /// model and an effort, each optional; admin page only.
    SaveRoleDefaults {
        role: String,
        #[serde(default)]
        agent: Option<crate::spawn::Agent>,
        #[serde(default)]
        claude_model: Option<String>,
        #[serde(default)]
        claude_effort: Option<String>,
        #[serde(default)]
        codex_model: Option<String>,
        #[serde(default)]
        codex_effort: Option<String>,
    },
    /// What a session the user starts with `role` would run, with the
    /// role's defaults and these values (REQ-045); admin page only.
    SpawnPreview {
        role: String,
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        agent: Option<crate::spawn::Agent>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
    },
    /// Set or clear (`short_name: null`) a project's short name, and/or the
    /// terminal; admin page only.
    SaveSpawnSettings {
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        short_name: Option<String>,
        #[serde(default)]
        terminal: Option<crate::spawn::Terminal>,
        /// How sessions the user starts run (REQ-034).
        #[serde(default)]
        claude: Option<crate::spawn::ClaudeRun>,
        #[serde(default)]
        codex: Option<crate::spawn::CodexRun>,
        #[serde(default)]
        headroom: Option<crate::usage::headroom::Thresholds>,
    },
    /// Phone access and paired phones (REQ-036); admin page only.
    Phones,
    /// Turn phone access on or off; a port left out keeps the saved one.
    PhoneAccess {
        enabled: bool,
        #[serde(default)]
        port: Option<u16>,
    },
    /// Show a new one-time pairing code; it replaces an open one.
    PhoneOffer,
    /// Accept or decline the phone that used the code `id`.
    PhoneConfirm {
        id: uuid::Uuid,
        accept: bool,
    },
    PhoneUnpair {
        device_id: uuid::Uuid,
    },
    /// Change how phones reach the bridge (REQ-047); admin page only, after
    /// the user confirmed. `from` is the mode the page showed: a stale page
    /// is refused. Unpairs every phone and ends their sessions.
    PhoneMode {
        mode: crate::phone::model::PhoneMode,
        from: crate::phone::model::PhoneMode,
    },
    /// Let one phone send as the user in no-certificate mode (REQ-047 A-2);
    /// admin page only.
    PhoneSendAsUser {
        device_id: uuid::Uuid,
        enabled: bool,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Reply {
    Health {
        pid: u32,
    },
    Sessions {
        sessions: Vec<Session>,
        recent_messages: Vec<Receipt>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        headroom: Option<crate::usage::headroom::HeadroomView>,
        /// Paired bridges that did not answer the listing.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unavailable_hosts: Vec<String>,
    },
    Receipt {
        receipt: Receipt,
    },
    Status {
        pid: u32,
        sessions: usize,
        messages: Vec<Receipt>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        headroom: Option<crate::usage::headroom::HeadroomView>,
    },
    Lan {
        lan: crate::lan::model::LanView,
    },
    Pairing {
        id: uuid::Uuid,
        host: String,
        expires_in: u64,
    },
    Paired {
        host: String,
        key: String,
    },
    WrongCode {
        attempts_left: u8,
    },
    Unpaired {
        host: String,
    },
    Admin {
        url: String,
    },
    Messages {
        /// This laptop's user address: messages to it are replies to the user.
        user: crate::domain::SessionId,
        messages: Vec<MessageView>,
    },
    ShuttingDown {
        pid: u32,
    },
    Channels {
        channels: std::collections::BTreeMap<String, ChannelSettings>,
    },
    Remotes {
        remotes: Vec<RemoteView>,
    },
    Roles {
        roles: Vec<crate::roles::Role>,
        /// Session name to role name.
        assignments: std::collections::BTreeMap<String, String>,
        /// The roles folder (REQ-037); empty for the phone.
        #[serde(default)]
        folder: String,
        /// Each role's file, by role name.
        #[serde(default)]
        files: std::collections::BTreeMap<String, RoleFile>,
        /// Files in the folder that are not roles, and why.
        #[serde(default)]
        not_loaded: Vec<crate::roles::NotLoaded>,
        /// Each role's start defaults (REQ-045), by role name; empty for the phone.
        #[serde(default)]
        defaults: std::collections::BTreeMap<String, crate::spawn::choice::RoleDefaults>,
    },
    Schedules {
        schedules: Vec<ScheduleView>,
        /// The user's own crontab lines, shown read-only.
        other_lines: Vec<String>,
        /// False where there is no crontab (Windows).
        available: bool,
        /// Why the crontab could not be read; the schedules are still listed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// A session is starting in a terminal window under `name`.
    Spawned {
        name: String,
        project: String,
        agent: crate::spawn::Agent,
        role: String,
        /// The model and effort used, and where each came from (REQ-045);
        /// none is the agent's own default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<Chosen>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Chosen>,
    },
    /// The session's process was asked to end.
    Closed {
        name: String,
    },
    /// What a launched terminal starts.
    Launch {
        agent: crate::spawn::Agent,
        cwd: std::path::PathBuf,
        name: String,
        prompt: String,
        /// Arguments before the session's own (REQ-034).
        #[serde(default)]
        run_args: Vec<String>,
        /// A restart continues this conversation (REQ-049).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume: Option<crate::spawn::launch::ResumeLaunch>,
    },
    SpawnSettings {
        #[serde(flatten)]
        settings: crate::spawn::SpawnSettings,
        /// The command a session the user starts would run, per agent.
        preview: std::collections::BTreeMap<String, String>,
        /// The user's Codex app server is there, so `codex.remote` applies
        /// (REQ-041).
        #[serde(default)]
        app_server: bool,
    },
    /// What a session the user starts would run (REQ-045).
    SpawnPreview {
        agent: crate::spawn::Agent,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<Chosen>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<Chosen>,
        /// The command, as the Run tab shows it.
        command: String,
        headroom: crate::usage::headroom::HeadroomView,
    },
    Projects {
        projects: Vec<crate::projects::ProjectView>,
    },
    /// One issue (REQ-043).
    IssueShown {
        issue: crate::issues::view::IssueView,
    },
    /// `list_issues`: the rows and the same as a Markdown table.
    IssueList {
        rows: Vec<crate::issues::view::IssueRow>,
        table: String,
        /// The project's open release cards with their progress, listed
        /// apart from the issues when no `kind` was asked for (REQ-052).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        releases: Vec<crate::issues::view::ReleaseRow>,
    },
    IssueBoard {
        #[serde(flatten)]
        board: crate::issues::view::Board,
    },
    /// A page of the Issues tab's List (REQ-043 A-1): `total` rows before
    /// paging, `pages` of 100 (at least 1).
    IssueRows {
        rows: Vec<crate::issues::view::ListRow>,
        total: usize,
        page: usize,
        pages: usize,
    },
    /// A project's goal as stored after a change (REQ-043 A-2 W-10).
    ProjectGoal {
        goal: Option<String>,
    },
    /// A project's workflow (REQ-048): `version` is what a save carries
    /// (0 while REQ-043's default applies), `counts` the issues per state.
    Workflow {
        workflow: crate::workflow::Workflow,
        default_workflow: crate::workflow::Workflow,
        version: u64,
        default: bool,
        counts: std::collections::BTreeMap<crate::workflow::StateId, usize>,
        warnings: Vec<crate::workflow::Problem>,
        /// Empty for a workflow the bridge saved; a stored one that no
        /// longer validates lists why.
        errors: Vec<crate::workflow::Problem>,
    },
    /// `workflow_check`: every error (nothing would be saved when any),
    /// the warnings, and how many issues each removed state moves.
    WorkflowCheck {
        errors: Vec<crate::workflow::Problem>,
        warnings: Vec<crate::workflow::Problem>,
        moving: std::collections::BTreeMap<crate::workflow::StateId, usize>,
    },
    /// One requirement (REQ-044) and the trace it was read with.
    Requirement {
        requirement: crate::requirements::view::RequirementView,
        trace: crate::requirements::view::TraceState,
    },
    /// `list_requirements`: the rows and the same as a Markdown table.
    RequirementList {
        rows: Vec<crate::requirements::view::RequirementRow>,
        table: String,
    },
    /// The Requirements tab's list.
    Requirements {
        #[serde(flatten)]
        tree: crate::requirements::view::Tree,
    },
    TraceSummary {
        trace: crate::requirements::view::TraceSummary,
    },
    /// What a restart would run (REQ-049).
    RestartPreview {
        pid: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<crate::spawn::launch::LaunchRecord>,
        args: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refused: Option<String>,
        /// An override that does not pass its check (as the restart would).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// The session is restarting (REQ-049).
    Restarting {
        name: String,
    },
    /// What an edit did to each copy (REQ-046).
    Edited {
        copies: Vec<EditedCopy>,
    },
    /// A project's requirements as a register text.
    RequirementsExport {
        text: String,
    },
    /// How many requirements an import added.
    RequirementsImported {
        count: usize,
    },
    /// A trace report and whether `--check` fails on it (any gap).
    TraceReport {
        report: String,
        fails: bool,
    },
    /// Session id to what waits for it; sessions with nothing waiting are left out.
    Waiting {
        waiting: std::collections::BTreeMap<String, crate::waiting::WaitingView>,
    },
    /// This laptop first, then paired bridges by name; local sessions only.
    Usage {
        hosts: Vec<crate::usage::HostUsageView>,
        sessions: Vec<crate::usage::SessionUsageView>,
    },
    /// A channel post: one receipt per reached session, and who could not be reached.
    Posted {
        project: String,
        receipts: Vec<Receipt>,
        failed: Vec<String>,
        /// Sessions a scheduled run left out because its previous post to
        /// them is still unread (REQ-025), one line each.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skipped: Vec<String>,
    },
    Phones {
        phones: crate::phone::view::PhonesView,
    },
    ChannelPage {
        lines: Vec<crate::channel::ChannelLine>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        older: Option<uuid::Uuid>,
        states: std::collections::BTreeMap<uuid::Uuid, crate::domain::Delivery>,
        notice: String,
    },
    /// A session's stream (M-20), lines oldest first.
    SessionPage {
        session_id: String,
        lines: Vec<crate::channel::ChannelLine>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        older: Option<uuid::Uuid>,
        states: std::collections::BTreeMap<uuid::Uuid, crate::domain::Delivery>,
    },
    /// A channel as `read_channel` returns it (M-11).
    Channel {
        project: String,
        lines: Vec<crate::channel::ToolLine>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        older: Option<String>,
        note: String,
    },
    /// An upload begun (REQ-051): send `total` chunks of `chunk_max` bytes
    /// (the last may be shorter) within `expires_in` seconds.
    AttachmentBegin {
        upload_id: uuid::Uuid,
        chunk_max: u64,
        total: u64,
        expires_in: u64,
    },
    AttachmentChunk {
        received: u64,
        total: u64,
    },
    /// A stored image.
    Attachment {
        attachment: crate::attachments::Attachment,
    },
    AttachmentCancel,
    AttachmentThumb {
        mime: String,
        data: String,
        width: u32,
        height: u32,
    },
    AttachmentRead {
        mime: String,
        data: String,
        index: u64,
        total: u64,
    },
    AttachmentsUsage {
        count: u64,
        bytes: u64,
    },
    Error {
        message: String,
    },
    /// The request was refused because what it changes changed since it was
    /// read (REQ-037): read again, then retry. HTTP 409 on the admin page
    /// and the phone.
    Conflict {
        message: String,
    },
}

/// The fields of `raw` (a request as sent) that `request` (as read) does
/// not have, which serde ignores: a start refuses them (REQ-045 AC-12).
pub fn unknown_fields(raw: &serde_json::Value, request: &Request) -> Vec<String> {
    let known = serde_json::to_value(request).unwrap_or_default();
    match (raw.as_object(), known.as_object()) {
        (Some(raw), Some(known)) => raw
            .keys()
            .filter(|key| !known.contains_key(*key))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// A model or effort a spawn uses and where it came from (REQ-045).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    pub value: String,
    pub source: crate::spawn::choice::Source,
}
impl Chosen {
    /// The model and effort of a choice, for a reply.
    pub fn of(choice: &crate::spawn::choice::RunChoice) -> (Option<Chosen>, Option<Chosen>) {
        (
            choice.model().map(|(m, source)| Chosen {
                value: m.as_str().to_owned(),
                source: *source,
            }),
            choice.effort().map(|(e, source)| Chosen {
                value: e.to_owned(),
                source,
            }),
        )
    }
}

/// A role's file (REQ-037).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleFile {
    /// Where it is on this laptop; empty for the phone.
    pub path: String,
    /// Its content version as last read; none for the built-in root prompt
    /// used in place of a root.md that is not loaded.
    #[serde(default)]
    pub version: Option<String>,
}

#[cfg(test)]
mod assignment_contract_tests {
    use super::Request;

    /* REQ-060: current assignment input accepts assigned and rejects obsolete
    competing fields, including mixed writes, at the actual wire boundary. */
    #[test]
    fn issue_assignment_wire_rejects_legacy_fields() {
        for base in [
            serde_json::json!({"method":"create_issue", "sender":"codex:test", "title":"Task", "assigned":"developer1"}),
            serde_json::json!({"method":"update_issue", "sender":"codex:test", "number":1, "assigned":"developer1"}),
            serde_json::json!({"method":"list_issues", "sender":"codex:test", "assigned":"developer1"}),
            serde_json::json!({"method":"issue_rows", "project":"/project", "assigned":"developer1"}),
        ] {
            assert!(serde_json::from_value::<Request>(base.clone()).is_ok());
            for obsolete in ["owner", "reviewer", "qa_owner"] {
                let mut mixed = base.clone();
                mixed[obsolete] = serde_json::json!("other");
                assert!(serde_json::from_value::<Request>(mixed).is_err());
            }
        }
        let create = serde_json::json!({"method":"create_issue", "sender":"codex:test", "title":"Task", "assigned":"developer1", "release":"0.8.0"});
        let parsed: Request = serde_json::from_value(create).unwrap();
        let roundtrip = serde_json::to_value(parsed).unwrap();
        assert_eq!(roundtrip["assigned"], "developer1");
        assert_eq!(roundtrip["release"], "0.8.0");
        assert!(roundtrip.get("owner").is_none());
    }
}
