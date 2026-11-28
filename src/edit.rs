//! Editing and deleting the user's unread messages (REQ-046): where a
//! message is, whether it can change there and why not, and the state
//! steps of an edit. Pure.
use crate::{domain::Delivery, store::Envelope};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Where a message is, derived from it and never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// The bridge still holds it (pending, held, paused).
    Bridge,
    /// In a live local Codex session's own queue; `app_server` when the
    /// user's Codex app server can take it out.
    CodexQueue { app_server: bool },
    /// In Claude's native inbox: Claude cannot take it back.
    ClaudeInbox,
    /// The paired bridge on `host` owns its delivery.
    Peer { host: String },
    /// Handed over, delivered or given up.
    Final,
}

/// Why a message cannot change: the page shows it instead of the action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    AlreadyRead,
    CodexWithoutAppServer,
    ClaudeInbox,
    HandingOver,
    OnPeer(String),
    Delivered,
    NotDelivered,
    Uncertain,
    /// A hand-over to a running Codex turn was sent (REQ-015): taking it
    /// out and sending it again could deliver it twice.
    HandedToTurn,
    /// Save or cancel of a message that is not being edited.
    NotEditing,
    /// The record of hand-overs to running turns cannot be read.
    CannotTell,
    /// Codex's queue cannot be read.
    QueueUnreadable,
}
impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reason::AlreadyRead => f.write_str("already read"),
            Reason::CodexWithoutAppServer => {
                f.write_str("in Codex's queue; start the app server to change it")
            }
            Reason::ClaudeInbox => f.write_str("in Claude's inbox; Claude cannot take it back"),
            Reason::HandingOver => f.write_str("being handed over"),
            Reason::OnPeer(host) => write!(f, "on {host}; change it there"),
            Reason::Delivered => f.write_str("delivered"),
            Reason::NotDelivered => f.write_str("not delivered"),
            Reason::Uncertain => f.write_str("delivery uncertain; check the session"),
            Reason::HandedToTurn => f.write_str("already handed to the running turn"),
            Reason::NotEditing => f.write_str("not being edited; reload"),
            Reason::CannotTell => {
                f.write_str("cannot tell whether Codex already has it; try again")
            }
            Reason::QueueUnreadable => f.write_str("cannot read Codex's queue; try again"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Allowed,
    Refused(Reason),
}
impl Change {
    pub fn allowed(&self) -> bool {
        *self == Change::Allowed
    }
}

/// Where `delivery` is for a recipient that is (or is not) a Codex session,
/// with or without the user's Codex app server. Pure.
pub fn location(delivery: &Delivery, codex: bool, app_server: bool) -> Location {
    match delivery {
        Delivery::Pending { .. } | Delivery::Held { .. } | Delivery::Paused => Location::Bridge,
        Delivery::Queued if codex => Location::CodexQueue { app_server },
        Delivery::Queued => Location::ClaudeInbox,
        Delivery::Forwarded { host } => Location::Peer { host: host.clone() },
        Delivery::Dispatching
        | Delivery::Delivered
        | Delivery::Refused { .. }
        | Delivery::Uncertain { .. } => Location::Final,
    }
}

/// Whether the user may edit the message (AC-1): no catch-all, so a new
/// state needs a decision here.
pub fn editable(delivery: &Delivery, location: &Location) -> Change {
    match delivery {
        Delivery::Pending { .. } | Delivery::Held { .. } | Delivery::Paused => Change::Allowed,
        Delivery::Queued => match location {
            Location::CodexQueue { app_server: true } => Change::Allowed,
            Location::CodexQueue { app_server: false } => {
                Change::Refused(Reason::CodexWithoutAppServer)
            }
            Location::ClaudeInbox | Location::Bridge | Location::Peer { .. } | Location::Final => {
                Change::Refused(Reason::ClaudeInbox)
            }
        },
        Delivery::Dispatching => Change::Refused(Reason::HandingOver),
        Delivery::Forwarded { host } => Change::Refused(Reason::OnPeer(host.clone())),
        Delivery::Delivered => Change::Refused(Reason::Delivered),
        Delivery::Refused { .. } => Change::Refused(Reason::NotDelivered),
        Delivery::Uncertain { .. } => Change::Refused(Reason::Uncertain),
    }
}

/// Whether the user may delete the message (AC-1): the same table.
pub fn deletable(delivery: &Delivery, location: &Location) -> Change {
    editable(delivery, location)
}

/// What the user does to a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Open,
    Save,
    Cancel,
    Delete,
}

/// The reason a message cannot change, from its state alone.
fn final_reason(delivery: &Delivery) -> Reason {
    match editable(delivery, &Location::Final) {
        Change::Refused(reason) => reason,
        Change::Allowed => Reason::NotEditing,
    }
}

/// The delivery after `op` (REQ-046 flow), for a message the caller found
/// changeable where it is. Delivered, refused and uncertain never change;
/// only save and cancel leave `paused`.
///
/// Precondition: Open and Delete from `Queued` are valid only for a Codex
/// message just taken out of Codex's queue (`thread/queue/delete`
/// succeeded); never call them for a Claude `queued` message.
pub fn step(delivery: &Delivery, op: Op) -> Result<Delivery, Reason> {
    match (op, delivery) {
        (Op::Open, Delivery::Pending { .. } | Delivery::Held { .. } | Delivery::Queued) => {
            Ok(Delivery::Paused)
        }
        (Op::Open, Delivery::Paused) => Ok(Delivery::Paused),
        (Op::Save, Delivery::Paused) => Ok(Delivery::Pending {
            reason: "Edited; waiting for destination".into(),
        }),
        (Op::Cancel, Delivery::Paused) => Ok(Delivery::Pending {
            reason: "Waiting for destination".into(),
        }),
        (
            Op::Delete,
            Delivery::Pending { .. } | Delivery::Held { .. } | Delivery::Paused | Delivery::Queued,
        ) => Ok(Delivery::Refused {
            reason: "removed by the user".into(),
        }),
        (
            Op::Save | Op::Cancel,
            Delivery::Pending { .. } | Delivery::Held { .. } | Delivery::Queued,
        ) => Err(Reason::NotEditing),
        (
            _,
            Delivery::Dispatching
            | Delivery::Forwarded { .. }
            | Delivery::Delivered
            | Delivery::Refused { .. }
            | Delivery::Uncertain { .. },
        ) => Err(final_reason(delivery)),
    }
}

/// The version a page holds for a message: the first 16 hex characters of
/// SHA-256 over its delivery and text, so any change makes it stale (AC-12).
pub fn version(envelope: &Envelope) -> String {
    let mut hash = Sha256::new();
    // A delivery holds strings only: it always serializes.
    hash.update(serde_json::to_vec(&envelope.delivery).expect("delivery always serializes"));
    hash.update([0]);
    hash.update(envelope.message.as_bytes());
    hash.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What the page shows about changing a message (AC-10, AC-15).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeView {
    pub edit: bool,
    pub delete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
pub fn change_view(delivery: &Delivery, location: &Location) -> ChangeView {
    let (edit, delete) = (editable(delivery, location), deletable(delivery, location));
    let reason = match (&edit, &delete) {
        (Change::Refused(reason), _) | (_, Change::Refused(reason)) => Some(reason.to_string()),
        _ => None,
    };
    ChangeView {
        edit: edit.allowed(),
        delete: delete.allowed(),
        reason,
    }
}

#[cfg(test)]
#[path = "edit_tests.rs"]
mod tests;
