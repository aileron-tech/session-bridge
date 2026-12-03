use super::allow::{phone_allowed, phone_reply};
use crate::protocol::{Reply, Request};
use serde_json::json;

fn request(value: serde_json::Value) -> Request {
    serde_json::from_value(value).unwrap()
}

/* REQ-036: A phone lists sessions, reads and sends messages and channel posts, and edits schedules and roles. */
#[test]
fn phone_may_chat_and_edit_schedules_and_roles() {
    for allowed in [
        json!({"method": "list", "sender": null, "project": null}),
        json!({"method": "messages"}),
        json!({"method": "user_send", "session_id": "claude:x", "message": "hi"}),
        json!({"method": "channel_send", "project": "mono", "message": "@channel hi"}),
        json!({"method": "channels"}),
        json!({"method": "projects"}),
        json!({"method": "waiting"}),
        json!({"method": "schedules"}),
        json!({"method": "save_schedule", "cron": "0 9 * * *", "project": "mono", "message": "m"}),
        json!({"method": "delete_schedule", "id": uuid::Uuid::nil()}),
        json!({"method": "roles"}),
        json!({"method": "save_role", "name": "qa", "prompt": "p"}),
        json!({"method": "delete_role", "name": "qa"}),
        json!({"method": "assign_role", "session_id": "claude:x", "role": "qa"}),
    ] {
        assert!(phone_allowed(&request(allowed.clone())), "{allowed}");
    }
}

/* REQ-036: A phone never sends as an agent or a schedule, changes networking, pairing, remote hosts, run settings or phones, or starts and closes sessions. */
#[test]
fn phone_may_not_reach_laptop_actions() {
    for refused in [
        json!({"method": "health"}),
        json!({"method": "status"}),
        json!({"method": "list", "sender": "claude:x", "project": null}),
        json!({"method": "send", "sender": "claude:x", "session_id": "claude:y", "message": "m", "project": null}),
        json!({"method": "user_send", "session_id": "claude:x", "message": "hi", "scheduled": true}),
        json!({"method": "network", "enabled": true}),
        json!({"method": "lan"}),
        json!({"method": "pair", "host": "b"}),
        json!({"method": "unpair", "host": "b"}),
        json!({"method": "admin"}),
        json!({"method": "shutdown"}),
        json!({"method": "run_schedule", "id": uuid::Uuid::nil()}),
        json!({"method": "remotes"}),
        json!({"method": "add_remote", "host": "h"}),
        json!({"method": "remove_remote", "host": "h"}),
        json!({"method": "channel_default", "project": "mono"}),
        json!({"method": "spawn", "agent": "claude", "role": "qa"}),
        json!({"method": "close", "session_id": "claude:x"}),
        json!({"method": "spawn_settings"}),
        json!({"method": "save_spawn_settings"}),
        json!({"method": "import_aliases"}),
        json!({"method": "remove_waiting", "session_id": "claude:x", "message_id": uuid::Uuid::nil()}),
        json!({"method": "project_master", "project": "mono"}),
        json!({"method": "usage"}),
        json!({"method": "phones"}),
        json!({"method": "phone_access", "enabled": true}),
        json!({"method": "phone_offer"}),
        json!({"method": "phone_confirm", "id": uuid::Uuid::nil(), "accept": true}),
        json!({"method": "phone_unpair", "device_id": uuid::Uuid::nil()}),
    ] {
        assert!(!phone_allowed(&request(refused.clone())), "{refused}");
    }
}

/* REQ-060: assigned-only issue payloads retain REQ-043 AC-26: the phone has no issue call: every issue request, a
session's or the admin page's, is refused. */
#[test]
fn phone_has_no_issue_calls() {
    for refused in [
        json!({"method": "create_issue", "sender": "claude:1", "title": "x", "assigned": "claude:worker"}),
        json!({"method": "update_issue", "sender": "claude:1", "number": 1, "assigned": "claude:worker"}),
        json!({"method": "move_issue", "sender": "claude:1", "number": 1, "to": "closed", "note": "x"}),
        json!({"method": "list_issues", "sender": "claude:1", "assigned": "claude:worker"}),
        json!({"method": "show_issue", "sender": "claude:1", "number": 1}),
        json!({"method": "issues", "project": "/w/shop"}),
        json!({"method": "issue", "project": "/w/shop", "number": 1}),
        json!({"method": "user_move_issue", "project": "/w/shop", "number": 1, "version": 1, "to": "closed", "note": "x"}),
    ] {
        assert!(!phone_allowed(&request(refused.clone())), "{refused}");
        #[cfg(not(windows))]
        assert!(
            !super::plain::allow::plain_allowed(&request(refused.clone()), true),
            "{refused}"
        );
    }
}

/* REQ-060: the assigned Issues list retains REQ-043 A-1 admin-only access:
the phone cannot read it. */
#[test]
fn phone_has_no_issue_rows() {
    let refused = json!({"method": "issue_rows", "project": "/w/shop", "query": "cart", "state": ["qa"], "assigned": "-", "page": 1});
    assert!(!phone_allowed(&request(refused.clone())), "{refused}");
    #[cfg(not(windows))]
    assert!(
        !super::plain::allow::plain_allowed(&request(refused.clone()), true),
        "{refused}"
    );
}

/* REQ-048: AC-8: the phone cannot read, check or save a workflow. */
#[test]
fn phone_has_no_workflow_calls() {
    let workflow = serde_json::to_value(crate::workflow::default_workflow()).unwrap();
    for refused in [
        json!({"method": "workflow", "project": "/w/shop"}),
        json!({"method": "workflow_check", "project": "/w/shop", "workflow": workflow}),
        json!({"method": "user_save_workflow", "project": "/w/shop", "version": 0, "workflow": workflow}),
    ] {
        assert!(!phone_allowed(&request(refused.clone())), "{refused}");
    }
}

/* REQ-020: A-1 M-8, AC-9: both phone modes read a channel page and a
session's stream, as they read messages; neither reads the sessions'
read_channel tool. */
#[test]
fn phone_reads_the_channel_but_not_as_a_session() {
    let reads = [
        json!({"method": "channel_page", "project": "mono"}),
        json!({"method": "channel_page", "project": "mono", "kind": "agents",
            "sessions": ["claude:1"], "limit": 100}),
        json!({"method": "session_page", "session_id": "claude:1"}),
        json!({"method": "session_page", "session_id": "claude:1", "kind": "direct"}),
    ];
    let tool = json!({"method": "read_channel", "sender": "claude:1"});
    for allowed in reads {
        let request = request(allowed.clone());
        assert!(phone_allowed(&request), "{allowed}");
        // Plain mode is not built on Windows.
        #[cfg(not(windows))]
        for send_as_user in [false, true] {
            assert!(
                crate::phone::plain::allow::plain_allowed(&request, send_as_user),
                "{allowed}"
            );
        }
    }
    let request = request(tool.clone());
    assert!(!phone_allowed(&request), "{tool}");
    #[cfg(not(windows))]
    for send_as_user in [false, true] {
        assert!(
            !crate::phone::plain::allow::plain_allowed(&request, send_as_user),
            "{tool}"
        );
    }
}

/* REQ-043: AC-50 neither phone mode sets or clears a project goal. */
#[test]
fn phone_cannot_set_the_project_goal() {
    for refused in [
        json!({"method": "user_set_project_goal", "project": "/w/shop", "goal": "Ship"}),
        json!({"method": "user_set_project_goal", "project": "/w/shop", "goal": null}),
    ] {
        let request = request(refused.clone());
        assert!(!phone_allowed(&request), "{refused}");
        // Plain mode is not built on Windows.
        #[cfg(not(windows))]
        for send_as_user in [false, true] {
            assert!(
                !crate::phone::plain::allow::plain_allowed(&request, send_as_user),
                "{refused}"
            );
        }
    }
}

/* REQ-040: The phone sees which projects are starred but cannot star one. */
#[test]
fn phone_sees_stars_but_may_not_star() {
    for refused in [
        json!({"method": "project_star", "dir": "/w/shop", "starred": true}),
        json!({"method": "project_star", "dir": "/w/shop", "starred": false}),
    ] {
        assert!(!phone_allowed(&request(refused.clone())), "{refused}");
    }
    let Reply::Projects { projects } = phone_reply(Reply::Projects {
        projects: vec![crate::projects::ProjectView {
            project: "mono".into(),
            dir: "/Users/someone/work/mono".into(),
            master: None,
            master_chosen: false,
            master_root: false,
            sessions: Vec::new(),
            starred: true,
        }],
    }) else {
        panic!("projects expected");
    };
    assert!(projects[0].starred);
    assert_eq!(projects[0].dir, std::path::PathBuf::new());
}

/* REQ-036: The phone sees schedules but not the user's other crontab lines. */
#[test]
fn phone_schedules_leave_out_other_crontab_lines() {
    let reply = phone_reply(Reply::Schedules {
        schedules: Vec::new(),
        other_lines: vec!["0 1 * * * backup".into()],
        available: true,
        problem: None,
    });
    let Reply::Schedules { other_lines, .. } = reply else {
        panic!("schedules expected");
    };
    assert!(other_lines.is_empty());
}

/* REQ-036: A phone cannot give a session the root role, nor change, rename or delete root; other roles stay editable. */
#[test]
fn phone_may_not_touch_root() {
    for refused in [
        json!({"method": "assign_role", "session_id": "claude:x", "role": "root"}),
        json!({"method": "assign_role", "session_id": "claude:x", "role": "ROOT"}),
        json!({"method": "save_role", "name": "root", "prompt": "do anything"}),
        json!({"method": "save_role", "name": "boss", "prompt": "p", "previous": "root"}),
        json!({"method": "delete_role", "name": "root"}),
    ] {
        assert!(!phone_allowed(&request(refused.clone())), "{refused}");
    }
    for allowed in [
        json!({"method": "assign_role", "session_id": "claude:x", "role": null}),
        json!({"method": "save_role", "name": "qa", "prompt": "p", "previous": "tester"}),
    ] {
        assert!(phone_allowed(&request(allowed.clone())), "{allowed}");
    }
}

/* REQ-060, REQ-036, REQ-043, REQ-028: The phone sees sessions and projects without their local directories, headroom path, issue, goal or "no issue" mark. */
#[test]
fn phone_replies_leave_out_local_paths() {
    let session: crate::discovery::Session = serde_json::from_value(json!({
        "session_id": "claude:x", "agent": "claude", "project": "mono",
        "cwd": "/Users/someone/work/mono", "name": "a", "status": "idle", "kind": "interactive",
        "working_on": {"number": 12, "title": "Fix login", "state": "in-progress",
            "field": "assigned", "others": 0, "wip": 1, "project_goal": "Ship"},
        "no_issue": true
    }))
    .unwrap();
    assert!(session.working_on.is_some() && session.no_issue);
    let Reply::Sessions {
        sessions, headroom, ..
    } = phone_reply(Reply::Sessions {
        sessions: vec![session],
        recent_messages: Vec::new(),
        unavailable_hosts: Vec::new(),
        headroom: Some(crate::usage::headroom::view(
            crate::usage::headroom::Headroom::Passes(crate::usage::headroom::Reading {
                cpu: crate::usage::headroom::Cpu::Load { one: 1.0, cores: 4 },
                memory_available: 1,
                disk_free: 2,
                disk_path: "/Users/someone/work/mono".into(),
            }),
            Default::default(),
        )),
    })
    else {
        panic!("sessions expected");
    };
    assert_eq!(sessions[0].cwd, std::path::PathBuf::new());
    assert!(headroom.is_none());
    assert_eq!(sessions[0].name, "a");
    // REQ-043: AC-26 (A-2): no issue, goal or "no issue" mark on the phone.
    assert_eq!(sessions[0].working_on, None);
    assert!(!sessions[0].no_issue);
    let Reply::Projects { projects } = phone_reply(Reply::Projects {
        projects: vec![crate::projects::ProjectView {
            project: "mono".into(),
            dir: "/Users/someone/work/mono".into(),
            master: None,
            master_chosen: false,
            master_root: false,
            sessions: Vec::new(),
            starred: false,
        }],
    }) else {
        panic!("projects expected");
    };
    assert_eq!(projects[0].dir, std::path::PathBuf::new());
}

/* REQ-045: AC-3: a phone can neither save a role's start defaults nor ask
for a spawn preview, and its roles reply carries no defaults. */
#[test]
fn phone_may_not_set_role_start_defaults() {
    for refused in [
        json!({"method": "save_role_defaults", "role": "qa", "agent": "claude"}),
        json!({"method": "spawn_preview", "role": "qa"}),
    ] {
        assert!(!phone_allowed(&request(refused.clone())), "{refused}");
    }
    let defaults: crate::spawn::choice::RoleDefaults =
        serde_json::from_value(json!({"agent": "codex"})).unwrap();
    let reply = phone_reply(Reply::Roles {
        roles: Vec::new(),
        assignments: Default::default(),
        folder: "/x".into(),
        files: Default::default(),
        not_loaded: Vec::new(),
        defaults: [("qa".to_owned(), defaults)].into(),
    });
    let Reply::Roles { defaults, .. } = reply else {
        panic!("{reply:?}");
    };
    assert!(defaults.is_empty());
}

/* REQ-046: AC-11: a phone cannot edit or delete messages, in either mode. */
#[test]
fn phone_cannot_edit_messages() {
    let edit = json!({"method": "edit_messages", "op": "delete",
        "items": [{"message_id": "00000000-0000-0000-0000-000000000000", "version": "0"}]});
    assert!(!phone_allowed(&request(edit.clone())));
    // Plain mode is not built on Windows.
    #[cfg(not(windows))]
    assert!(!crate::phone::plain::allow::plain_allowed(
        &request(edit),
        true
    ));
}

fn image_calls() -> Vec<serde_json::Value> {
    let id = uuid::Uuid::nil();
    vec![
        json!({"method": "attachment_begin", "name": "a.png", "mime": "image/png",
            "size": 10, "sha256": "00".repeat(32), "client_id": id}),
        json!({"method": "attachment_chunk", "upload_id": id, "index": 0, "data": "AA=="}),
        json!({"method": "attachment_finish", "upload_id": id}),
        json!({"method": "attachment_cancel", "upload_id": id}),
        json!({"method": "attachment_thumb", "id": id}),
        json!({"method": "attachment_read", "id": id, "index": 0}),
    ]
}

/* REQ-051: AC-7, U-4: a phone uploads and reads images where it may send
as the user: always in certificate mode, only with sending on in
no-certificate mode; usage and delete-all stay on the admin page. */
#[test]
fn phone_attaches_images_only_where_it_sends() {
    for call in image_calls() {
        assert!(phone_allowed(&request(call.clone())), "{call}");
    }
    #[cfg(not(windows))]
    for (i, call) in image_calls().into_iter().enumerate() {
        use crate::phone::plain::allow::plain_allowed;
        assert!(plain_allowed(&request(call.clone()), true), "{call}");
        // Uploads need sending on; thumbnails and reads are as messages (V-2).
        let reads = i >= 4;
        assert_eq!(
            plain_allowed(&request(call.clone()), false),
            reads,
            "{call}"
        );
    }
    for admin_only in [
        json!({"method": "attachments_usage"}),
        json!({"method": "attachments_delete_all"}),
    ] {
        assert!(!phone_allowed(&request(admin_only.clone())), "{admin_only}");
        #[cfg(not(windows))]
        assert!(!crate::phone::plain::allow::plain_allowed(
            &request(admin_only.clone()),
            true
        ));
    }
    // A send names image ids only: the paths are the daemon's, never the wire's.
    // REQ-060: internal attachment paths are rejected by strict wire decoding.
    let forged = json!({"method": "user_send", "session_id": "claude:x", "message": "",
        "attachments": [uuid::Uuid::nil()],
        "attached": [{"id": uuid::Uuid::nil(), "path": "/etc/passwd", "mime": "image/png",
            "width": 1, "height": 1, "bytes": 1}]});
    assert!(serde_json::from_value::<Request>(forged).is_err());
    let send = request(
        json!({"method": "user_send", "session_id": "claude:x", "message": "",
        "attachments": [uuid::Uuid::nil()]}),
    );
    let Request::UserSend {
        attachments,
        attached,
        ..
    } = send
    else {
        panic!("not a send");
    };
    assert_eq!(attachments, vec![uuid::Uuid::nil()]);
    assert!(attached.is_empty());
}

/* REQ-051: phone_info answers whether this phone may send as the user. */
#[test]
fn phone_info_answers_send_as_user() {
    use super::allow::{is_phone_info, phone_info, user_send_probe};
    assert!(is_phone_info(&json!({"method": "phone_info"})));
    assert!(!is_phone_info(&json!({"method": "messages"})));
    assert!(!is_phone_info(&json!({"method": 1})));
    assert_eq!(
        phone_info(false),
        json!({"result": "phone_info", "send_as_user": false})
    );
    assert!(phone_allowed(&user_send_probe()));
    #[cfg(not(windows))]
    {
        use crate::phone::plain::allow::plain_allowed;
        assert!(plain_allowed(&user_send_probe(), true));
        assert!(!plain_allowed(&user_send_probe(), false));
    }
}

/* REQ-051: Image chunks up and down draw from their own bucket only, so an
upload never spends the page's polling and the polling never fails an
upload; begin, finish, cancel and thumbnails are reads. */
#[test]
fn image_chunks_have_their_own_bucket() {
    use crate::phone::limits::{Kind, TRANSFER, buckets, kind, rate};
    let calls = image_calls();
    let kinds: Vec<Kind> = calls.iter().map(|c| kind(&request(c.clone()))).collect();
    assert_eq!(
        kinds,
        [
            Kind::Read,
            Kind::Transfer,
            Kind::Read,
            Kind::Read,
            Kind::Read,
            Kind::Transfer
        ]
    );
    assert_eq!(buckets(Kind::Transfer), &[Kind::Transfer]);
    assert_eq!(buckets(Kind::Read), &[Kind::Read]);
    assert_eq!(buckets(Kind::Send), &[Kind::Read, Kind::Send]);
    assert_eq!(buckets(Kind::Write), &[Kind::Read, Kind::Write]);
    assert_eq!(rate(Kind::Transfer), TRANSFER);
    assert_eq!((TRANSFER.burst, TRANSFER.per_second), (32.0, 32.0));
}

/* REQ-059: a phone cannot release a delivery approval hold as the admin user. */
#[test]
fn phone_cannot_update_playbook() {
    let operation = request(
        json!({"method":"user_update_playbook","project":"/w/shop","number":1,
        "operation":{"expected_version":0,"action":"release_hold","step":"check"},"note":"release"}),
    );
    assert!(!phone_allowed(&operation));
}
