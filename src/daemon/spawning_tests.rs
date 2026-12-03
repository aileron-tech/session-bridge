use super::{Event, Reply, Session, request_caller_sessions, resolve_start_directory};
use serde_json::json;

/* REQ-028: #54 resolves the same project directory for observation and starts. */
#[test]
fn start_directory_requires_one_real_project_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_string_lossy().into_owned();
    assert_eq!(
        resolve_start_directory(None, Some(path), &[]).unwrap(),
        std::fs::canonicalize(dir.path()).unwrap()
    );
    assert!(resolve_start_directory(None, None, &[]).is_err());
    assert!(resolve_start_directory(None, Some("missing-project".into()), &[]).is_err());
    let session = |cwd: &str| -> Session {
        serde_json::from_value(json!({"session_id":"codex:x","agent":"codex","project":"demo","cwd":cwd,"name":"worker","status":"open","kind":"session"})).unwrap()
    };
    assert!(
        resolve_start_directory(
            None,
            Some("demo".into()),
            &[session("/one"), session("/two")]
        )
        .is_err()
    );
}

/* REQ-028: A discovery result arriving after the caller refresh must not
replace the snapshot used to authorize its first control request. Keep the
other project's session too, so downstream scope checks retain their inputs. */
#[tokio::test]
async fn caller_lookup_keeps_its_snapshot_when_the_watcher_changes() {
    let caller = "codex:00000000-0000-0000-0000-000000000001";
    let session = |id: &str, project: &str| -> Session {
        serde_json::from_value(json!({
            "session_id": id, "agent": "codex", "project": project,
            "cwd": format!("/work/{project}"), "name": "worker",
            "status": "open", "kind": "session"
        }))
        .unwrap()
    };
    let (events, mut requests) = tokio::sync::mpsc::channel(2);
    let owner = tokio::spawn(async move {
        let mut live = vec![session(caller, "one"), session("other", "two")];
        let mut calls = 0;
        while let Some(event) = requests.recv().await {
            let reply = match event {
                Event::List { reply, .. } | Event::CallerSessions { reply, .. } => reply,
                _ => panic!("unexpected control event"),
            };
            calls += 1;
            reply
                .send(Ok((
                    Reply::Sessions {
                        sessions: live.clone(),
                        recent_messages: vec![],
                        unavailable_hosts: vec![],
                        headroom: None,
                    },
                    None,
                )))
                .unwrap();
            // An older successful watcher result arrives after the refresh.
            live.clear();
        }
        calls
    });
    let sessions = request_caller_sessions(&events, Some(caller))
        .await
        .unwrap();
    drop(events);
    let calls = owner.await.unwrap();
    assert_eq!(sessions.len(), 2, "the refreshed snapshot was replaced");
    assert_eq!(sessions[0].session_id, caller);
    assert_eq!(sessions[1].project, "two");
    assert_eq!(calls, 1, "the control request must use one owner snapshot");
}
