use super::{Event, Reply, Session, request_caller_sessions};
use serde_json::json;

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
