//! Which control requests a phone may make in no-certificate mode (REQ-047
//! A-1..A-3): reads of sessions, messages, channels, projects, waiting
//! counts, roles and schedules; sending as the user only when the user
//! turned it on for that phone. Never a role or schedule edit, nor anything
//! REQ-036 forbids. A separate match without a catch-all, so a new request
//! needs a decision for this mode too (AC-16).
use crate::protocol::Request;

pub fn plain_allowed(request: &Request, send_as_user: bool) -> bool {
    match request {
        Request::List { sender, .. } => sender.is_none(),
        // The phone writes as the user, never as a schedule (D-3: off by default).
        Request::UserSend { scheduled, .. } => send_as_user && !scheduled,
        Request::ChannelSend { .. } => send_as_user,
        // Uploads go with the user's sends (REQ-051 U-4): only with sending on.
        Request::AttachmentBegin { .. }
        | Request::AttachmentChunk { .. }
        | Request::AttachmentFinish { .. }
        | Request::AttachmentCancel { .. } => send_as_user,
        // Images are read as messages are (V-2).
        Request::AttachmentThumb { .. } | Request::AttachmentRead { .. } => true,
        Request::Messages
        | Request::ChannelPage { .. }
        | Request::SessionPage { .. }
        | Request::Channels
        | Request::Projects
        | Request::Waiting
        | Request::Schedules
        | Request::Roles => true,
        // A-3: no role or schedule edits in this mode.
        Request::SaveSchedule { .. }
        | Request::DeleteSchedule { .. }
        | Request::RunSchedule { .. }
        | Request::SaveRole { .. }
        | Request::DeleteRole { .. }
        | Request::AssignRole { .. }
        | Request::SaveRoleDefaults { .. }
        | Request::OpenRolesFolder => false,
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
        | Request::Remotes
        | Request::AddRemote { .. }
        | Request::RemoveRemote { .. }
        | Request::ChannelDefault { .. }
        | Request::Spawn { .. }
        | Request::Close { .. }
        | Request::ClaimSpawn { .. }
        | Request::SpawnSettings
        | Request::SaveSpawnSettings { .. }
        | Request::SpawnPreview { .. }
        | Request::ImportAliases
        | Request::RemoveWaiting { .. }
        | Request::EditMessages { .. }
        | Request::RestartPreview { .. }
        | Request::UserRestart { .. }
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
        | Request::AttachmentsUsage
        | Request::AttachmentsDeleteAll
        | Request::ReadChannel { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn request(value: serde_json::Value) -> Request {
        serde_json::from_value(value).unwrap()
    }

    /* REQ-047: AC-16: in no-certificate mode reads are allowed; role and
    schedule edits are refused; sending as the user (direct and channel) is
    refused until it is turned on for the phone, and never as a schedule. */
    #[test]
    fn allows_reads_and_sends_only_when_turned_on() {
        for read in [
            json!({"method": "list"}),
            json!({"method": "messages"}),
            json!({"method": "channels"}),
            json!({"method": "projects"}),
            json!({"method": "waiting"}),
            json!({"method": "roles"}),
            json!({"method": "schedules"}),
        ] {
            assert!(plain_allowed(&request(read.clone()), false), "{read}");
        }
        for edit in [
            json!({"method": "save_role", "name": "qa", "prompt": "x"}),
            json!({"method": "delete_role", "name": "qa"}),
            json!({"method": "assign_role", "session_id": "claude:1", "role": "qa"}),
            json!({"method": "delete_schedule", "id": "00000000-0000-0000-0000-000000000000"}),
            json!({"method": "phone_mode", "mode": "certificate", "from": "no_certificate"}),
            json!({"method": "list", "sender": "claude:1"}),
        ] {
            assert!(!plain_allowed(&request(edit.clone()), true), "{edit}");
        }
        let send = json!({"method": "user_send", "session_id": "claude:1", "message": "hi"});
        let post = json!({"method": "channel_send", "project": "mono", "message": "hi"});
        for value in [&send, &post] {
            assert!(!plain_allowed(&request(value.clone()), false), "{value}");
            assert!(plain_allowed(&request(value.clone()), true), "{value}");
        }
        let scheduled = json!({"method": "user_send", "session_id": "claude:1", "message": "hi", "scheduled": true});
        assert!(!plain_allowed(&request(scheduled), true));
    }
    /* REQ-048: AC-8: a phone in no-certificate mode cannot read, check or
    save a workflow, even with sending as the user turned on. */
    #[test]
    fn refuses_workflow_calls() {
        let workflow = serde_json::to_value(crate::workflow::default_workflow()).unwrap();
        for refused in [
            json!({"method": "workflow", "project": "/w/shop"}),
            json!({"method": "workflow_check", "project": "/w/shop", "workflow": workflow}),
            json!({"method": "user_save_workflow", "project": "/w/shop", "version": 0, "workflow": workflow}),
        ] {
            assert!(!plain_allowed(&request(refused.clone()), true), "{refused}");
        }
    }
    /* REQ-059: no-certificate phone access cannot release playbook holds. */
    #[test]
    fn refuses_playbook_recovery() {
        let operation = request(
            json!({"method":"user_update_playbook","project":"/w/shop","number":1,
            "operation":{"expected_version":0,"action":"release_hold","step":"check"},"note":"release"}),
        );
        assert!(!plain_allowed(&operation, true));
    }
}
