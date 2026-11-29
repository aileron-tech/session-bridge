use super::*;
use crate::{
    domain::{Delivery, Provider, SessionId},
    store::{self, Envelope},
};
use uuid::Uuid;

fn envelope(delivery: Delivery) -> Envelope {
    let id = || SessionId {
        provider: Provider::Claude,
        id: Uuid::new_v4(),
    };
    Envelope {
        message_id: Uuid::new_v4(),
        sender: id(),
        recipient: id(),
        message: "hello".into(),
        project: None,
        delivery,
        created_at: 1,
        scheduled: false,
        edited: false,
        previous: Vec::new(),
        codex_item: None,
        codex_store: None,
        post: None,
        attachments: Vec::new(),
    }
}

/* REQ-039: The first start copies the config files and folders into the data
folder and starts with an empty history; runtime files and old messages, even
those still in flight, stay behind, the old folder is left as it was, and a
data folder that exists is never touched. */
#[test]
fn first_start_copies_config_and_starts_an_empty_history() {
    let home = tempfile::tempdir().unwrap();
    let old = home.path().join("old");
    let data = home.path().join(".session-bridge");
    for dir in ["messages", "roles", "network", "update"] {
        fs::create_dir_all(old.join(dir)).unwrap();
    }
    fs::write(old.join("user.json"), "{\"provider\":\"user\"}").unwrap();
    fs::write(old.join("roles/qa.md"), "You test.").unwrap();
    fs::write(old.join("network/identity.json"), "{}").unwrap();
    fs::write(old.join("daemon.lock"), "").unwrap();
    fs::write(old.join("update/latest.json"), "{}").unwrap();
    let waiting = envelope(Delivery::Pending { reason: "x".into() });
    let done = envelope(Delivery::Delivered);
    for e in [&waiting, &done] {
        store::write_json(
            &old.join("messages").join(format!("{}.json", e.message_id)),
            e,
        )
        .unwrap();
    }

    let outcome = prepare(&old, &data).unwrap();
    assert_eq!(outcome, Outcome::Copied { files: 3 });
    assert_eq!(
        fs::read_to_string(data.join("roles/qa.md")).unwrap(),
        "You test."
    );
    assert!(data.join("user.json").is_file());
    assert!(data.join("network/identity.json").is_file());
    for left in ["daemon.lock", "update", "messages"] {
        assert!(!data.join(left).exists(), "{left} was copied");
    }
    let history = store::Store::open(data.clone())
        .unwrap()
        .messages()
        .unwrap();
    assert!(history.is_empty(), "messages were carried over");
    for e in [&waiting, &done] {
        assert!(
            old.join("messages")
                .join(format!("{}.json", e.message_id))
                .is_file()
        );
    }
    assert!(!home.path().join(".session-bridge.migrating").exists());

    fs::write(data.join("user.json"), "changed").unwrap();
    assert_eq!(prepare(&old, &data).unwrap(), Outcome::Present);
    assert_eq!(
        fs::read_to_string(data.join("user.json")).unwrap(),
        "changed"
    );
}

/* REQ-039: Without an old folder, or with one that holds only runtime files
or old messages, the data folder simply starts empty. */
#[test]
fn starts_fresh_without_old_data() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join(".session-bridge");
    assert_eq!(
        prepare(&home.path().join("none"), &data).unwrap(),
        Outcome::Fresh
    );
    let runtime = home.path().join("state");
    fs::create_dir_all(&runtime).unwrap();
    fs::write(runtime.join("daemon.lock"), "").unwrap();
    assert_eq!(prepare(&runtime, &data).unwrap(), Outcome::Fresh);
    fs::create_dir_all(runtime.join("messages")).unwrap();
    store::write_json(
        &runtime.join("messages").join("old.json"),
        &envelope(Delivery::Pending { reason: "x".into() }),
    )
    .unwrap();
    assert_eq!(prepare(&runtime, &data).unwrap(), Outcome::Fresh);
    assert!(!data.exists());
}
