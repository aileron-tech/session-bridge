use super::*;
use proptest::prelude::*;

fn states() -> Vec<Delivery> {
    vec![
        Delivery::Pending { reason: "x".into() },
        Delivery::Held { reason: "x".into() },
        Delivery::Paused,
        Delivery::Queued,
        Delivery::Dispatching,
        Delivery::Forwarded {
            host: "laptop-b".into(),
        },
        Delivery::Delivered,
        Delivery::Refused { reason: "x".into() },
        Delivery::Uncertain { reason: "x".into() },
    ]
}

/* REQ-046: AC-1: edit and delete follow the per-state table for every
delivery state and location, with the page's reason where they cannot. */
#[test]
fn follows_the_table_for_every_state_and_place() {
    let reason = |d: &Delivery, codex: bool, server: bool| {
        let view = change_view(d, &location(d, codex, server));
        assert_eq!(view.edit, view.delete, "{d:?}");
        view.reason
    };
    for d in [
        Delivery::Pending { reason: "x".into() },
        Delivery::Held { reason: "x".into() },
        Delivery::Paused,
    ] {
        for (codex, server) in [(false, false), (true, false), (true, true)] {
            assert_eq!(reason(&d, codex, server), None, "{d:?}");
        }
    }
    assert_eq!(reason(&Delivery::Queued, true, true), None);
    assert_eq!(
        reason(&Delivery::Queued, true, false).as_deref(),
        Some("in Codex's queue; start the app server to change it")
    );
    assert_eq!(
        reason(&Delivery::Queued, false, true).as_deref(),
        Some("in Claude's inbox; Claude cannot take it back")
    );
    for (d, text) in [
        (Delivery::Dispatching, "being handed over"),
        (
            Delivery::Forwarded {
                host: "laptop-b".into(),
            },
            "on laptop-b; change it there",
        ),
        (Delivery::Delivered, "delivered"),
        (Delivery::Refused { reason: "x".into() }, "not delivered"),
        (
            Delivery::Uncertain { reason: "x".into() },
            "delivery uncertain; check the session",
        ),
    ] {
        for (codex, server) in [(false, false), (true, true)] {
            assert_eq!(reason(&d, codex, server).as_deref(), Some(text), "{d:?}");
        }
    }
    assert_eq!(Reason::AlreadyRead.to_string(), "already read");
}

/* REQ-046: the flow: open pauses, save and cancel return to pending,
delete refuses as removed by the user; save or cancel without an open edit
is refused. */
#[test]
fn steps_through_the_edit_flow() {
    let pending = Delivery::Pending { reason: "x".into() };
    assert_eq!(step(&pending, Op::Open), Ok(Delivery::Paused));
    assert_eq!(step(&Delivery::Queued, Op::Open), Ok(Delivery::Paused));
    assert_eq!(step(&Delivery::Paused, Op::Open), Ok(Delivery::Paused));
    assert!(matches!(
        step(&Delivery::Paused, Op::Save),
        Ok(Delivery::Pending { .. })
    ));
    assert!(matches!(
        step(&Delivery::Paused, Op::Cancel),
        Ok(Delivery::Pending { .. })
    ));
    assert_eq!(step(&pending, Op::Save), Err(Reason::NotEditing));
    for d in [
        pending.clone(),
        Delivery::Held { reason: "x".into() },
        Delivery::Paused,
        Delivery::Queued,
    ] {
        assert_eq!(
            step(&d, Op::Delete),
            Ok(Delivery::Refused {
                reason: "removed by the user".into()
            })
        );
    }
    assert_eq!(
        step(&Delivery::Delivered, Op::Delete),
        Err(Reason::Delivered)
    );
}

/* REQ-046: AC-12: the version changes with the state or the text, and
only then. */
#[test]
fn versions_change_with_state_and_text() {
    let mut envelope: crate::store::Envelope = serde_json::from_value(serde_json::json!({
        "message_id": uuid::Uuid::nil(),
        "sender": {"provider": "user", "id": uuid::Uuid::nil()},
        "recipient": {"provider": "claude", "id": uuid::Uuid::nil()}, "message": "hi",
        "delivery": {"state": "pending", "reason": "x"}, "created_at": 1
    }))
    .unwrap();
    let first = version(&envelope);
    assert_eq!(first.len(), 16);
    assert_eq!(version(&envelope.clone()), first);
    envelope.edited = true;
    assert_eq!(version(&envelope), first, "only state and text count");
    envelope.message = "hi!".into();
    let second = version(&envelope);
    assert_ne!(second, first);
    envelope.delivery = Delivery::Paused;
    assert_ne!(version(&envelope), second);
}

fn any_op() -> impl Strategy<Value = Option<Op>> {
    prop_oneof![
        Just(Some(Op::Open)),
        Just(Some(Op::Save)),
        Just(Some(Op::Cancel)),
        Just(Some(Op::Delete)),
        Just(None),
    ]
}

proptest! {
    /* REQ-046: AC-2, AC-3: no sequence of edit, save, cancel, delete and
    restart (None) takes a message out of delivered, refused or uncertain,
    and a restart keeps a paused message paused. */
    #[test]
    fn final_states_never_change(start in 0..9usize, ops in proptest::collection::vec(any_op(), 0..30)) {
        let mut delivery = states()[start].clone();
        for op in ops {
            let before = delivery.clone();
            delivery = match op {
                Some(op) => step(&delivery, op).unwrap_or(delivery),
                None => crate::domain::recover_delivery(&delivery),
            };
            if matches!(before, Delivery::Delivered | Delivery::Refused { .. } | Delivery::Uncertain { .. }) {
                prop_assert_eq!(&delivery, &before);
            }
            if op.is_none() && before == Delivery::Paused {
                prop_assert_eq!(&delivery, &Delivery::Paused);
            }
        }
    }
}
