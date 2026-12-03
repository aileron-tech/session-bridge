//! Which control requests a paired phone may make (REQ-036). The match has
//! no catch-all arm, so a new request does not compile until its phone
//! policy is decided here.
use crate::{protocol::Request, spawn::is_root};

/// Sessions and messages, chat and channel posts as the user, schedules and
/// roles other than root. Never: agent traffic, networking and pairing,
/// remote hosts, starting or closing sessions, run settings and approvals,
/// project masters and stars, the root role, or phones.
pub fn phone_allowed(request: &Request) -> bool {
    match request {
        Request::List { sender, .. } => sender.is_none(),
        // The phone writes as the user, never as a schedule.
        Request::UserSend { scheduled, .. } => !scheduled,
        // Root starts and closes sessions (REQ-028): the phone may not give
        // it to a session, nor change or remove its instructions.
        Request::AssignRole { role, .. } => !is_root(role.as_deref()),
        Request::SaveRole { name, previous, .. } => {
            !is_root(Some(name)) && !is_root(previous.as_deref())
        }
        Request::DeleteRole { name } => !is_root(Some(name)),
        Request::Messages
        | Request::ChannelSend { .. }
        | Request::Channels
        | Request::Projects
        | Request::Waiting
        | Request::Schedules
        | Request::SaveSchedule { .. }
        | Request::DeleteSchedule { .. }
        | Request::Roles
        // The channel, as Messages (REQ-020 A-1 M-8).
        | Request::ChannelPage { .. }
        | Request::SessionPage { .. }
        // Images go with the user's sends (REQ-051 U-4).
        | Request::AttachmentBegin { .. }
        | Request::AttachmentChunk { .. }
        | Request::AttachmentFinish { .. }
        | Request::AttachmentCancel { .. }
        | Request::AttachmentThumb { .. }
        | Request::AttachmentRead { .. } => true,
        Request::Health
        | Request::Send { .. }
        | Request::Status
        | Request::NativePeer { .. }
        | Request::Network { .. }
        | Request::Lan
        | Request::Pair { .. }
        | Request::PairCode { .. }
        | Request::Unpair { .. }
        | Request::Admin
        | Request::Shutdown
        | Request::RunSchedule { .. }
        | Request::Remotes
        | Request::AddRemote { .. }
        | Request::RemoveRemote { .. }
        | Request::ChannelDefault { .. }
        | Request::Spawn { .. }
        | Request::Close { .. }
        | Request::ClaimSpawn { .. }
        | Request::SpawnSettings
        | Request::SaveSpawnSettings { .. }
        | Request::SaveRoleDefaults { .. }
        | Request::SpawnPreview { .. }
        | Request::ImportAliases
        | Request::RemoveWaiting { .. }
        // Editing messages is the admin page's (REQ-046 AC-11).
        | Request::EditMessages { .. }
        | Request::RestartPreview { .. }
        | Request::UserRestart { .. }
        | Request::ProjectMaster { .. }
        | Request::ProjectStar { .. }
        // Issues are not on the phone (REQ-043 AC-26).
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
        // Requirements are not on the phone (REQ-044).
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
        | Request::Usage
        | Request::Phones
        | Request::PhoneAccess { .. }
        | Request::PhoneOffer
        | Request::PhoneConfirm { .. }
        | Request::PhoneUnpair { .. }
        | Request::PhoneMode { .. }
        | Request::PhoneSendAsUser { .. }
        // Stored images are managed on the admin page (R-2).
        | Request::AttachmentsUsage
        | Request::AttachmentsDeleteAll
        // Sessions read the channel; the phone has the page (#42).
        | Request::ReadChannel { .. }
        | Request::OpenRolesFolder => false,
    }
}

/// Whether a phone call asks `phone_info` (REQ-051), which the phone
/// server answers itself: it is not a control request.
pub fn is_phone_info(body: &serde_json::Value) -> bool {
    body.get("method").and_then(serde_json::Value::as_str) == Some("phone_info")
}
/// The answer to `phone_info`.
pub fn phone_info(send_as_user: bool) -> serde_json::Value {
    serde_json::json!({"result": "phone_info", "send_as_user": send_as_user})
}
/// A plain direct message as the user, to ask an allowlist whether this
/// phone may send as the user.
pub fn user_send_probe() -> Request {
    Request::UserSend {
        session_id: String::new(),
        message: String::new(),
        channel: None,
        scheduled: false,
        team_report: false,
        attachments: Vec::new(),
        attached: Vec::new(),
        post: None,
    }
}

/// The phone's view of a reply: the user's other crontab lines and local
/// paths (session and project directories) stay on the laptop.
pub fn phone_reply(reply: crate::protocol::Reply) -> crate::protocol::Reply {
    match reply {
        crate::protocol::Reply::Sessions {
            sessions,
            recent_messages,
            unavailable_hosts,
            headroom: _,
        } => crate::protocol::Reply::Sessions {
            sessions: sessions
                .into_iter()
                .map(|session| crate::discovery::Session {
                    cwd: std::path::PathBuf::new(),
                    // Issues are not on the phone (REQ-043 AC-26).
                    working_on: None,
                    no_issue: false,
                    ..session
                })
                .collect(),
            recent_messages,
            unavailable_hosts,
            headroom: None,
        },
        crate::protocol::Reply::Projects { projects } => crate::protocol::Reply::Projects {
            projects: projects
                .into_iter()
                .map(|project| crate::projects::ProjectView {
                    dir: std::path::PathBuf::new(),
                    ..project
                })
                .collect(),
        },
        crate::protocol::Reply::Schedules {
            schedules,
            other_lines: _,
            available,
            problem,
        } => crate::protocol::Reply::Schedules {
            schedules,
            other_lines: Vec::new(),
            available,
            problem,
        },
        crate::protocol::Reply::Roles {
            roles,
            assignments,
            folder: _,
            files,
            not_loaded,
            defaults: _,
        } => crate::protocol::Reply::Roles {
            roles,
            assignments,
            folder: String::new(),
            files: files
                .into_iter()
                .map(|(name, file)| {
                    (
                        name,
                        crate::protocol::RoleFile {
                            path: String::new(),
                            ..file
                        },
                    )
                })
                .collect(),
            not_loaded: not_loaded
                .into_iter()
                .map(|n| crate::roles::NotLoaded {
                    reason: crate::roles::phone_reason(&n.reason),
                    ..n
                })
                .collect(),
            // Start defaults are the admin page's (REQ-045).
            defaults: Default::default(),
        },
        other => other,
    }
}
