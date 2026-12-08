use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Codex,
    Claude,
    Antigravity,
    /// The person at the keyboard, writing from the admin page (REQ-019).
    User,
    /// Automated bridge notifications; never a native agent or user.
    Bridge,
}
impl Provider {
    /// Whether this provider is a native coding-agent session (not the user or bridge).
    pub fn is_agent(&self) -> bool {
        matches!(self, Self::Codex | Self::Claude | Self::Antigravity)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionId {
    pub provider: Provider,
    pub id: Uuid,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ValidationError {
    #[error("Expected codex:<uuid>, claude:<uuid>, antigravity:<uuid> or user:<uuid>")]
    InvalidSession,
    #[error("Message must be nonempty, at most 16000 bytes, and contain no NUL")]
    InvalidMessage,
    #[error("Project must be a nonempty exact name or absolute directory path, without NUL")]
    InvalidProject,
}

impl SessionId {
    pub fn parse(value: &str) -> Result<Self, ValidationError> {
        let (provider, id) = value
            .split_once(':')
            .ok_or(ValidationError::InvalidSession)?;
        let provider = match provider {
            "codex" => Provider::Codex,
            "claude" => Provider::Claude,
            "antigravity" => Provider::Antigravity,
            "user" => Provider::User,
            "bridge" => Provider::Bridge,
            _ => return Err(ValidationError::InvalidSession),
        };
        let id = Uuid::parse_str(id).map_err(|_| ValidationError::InvalidSession)?;
        Ok(Self { provider, id })
    }
}
impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}",
            match self.provider {
                Provider::Codex => "codex",
                Provider::Claude => "claude",
                Provider::Antigravity => "antigravity",
                Provider::User => "user",
                Provider::Bridge => "bridge",
            },
            self.id
        )
    }
}
pub fn validate_message(message: &str) -> Result<(), ValidationError> {
    if message.trim().is_empty() || message.len() > 16000 || message.contains('\0') {
        return Err(ValidationError::InvalidMessage);
    }
    Ok(())
}
pub fn validate_project(project: &str) -> Result<(), ValidationError> {
    if project.trim().is_empty()
        || project.contains('\0')
        || (project.contains('/') && !std::path::Path::new(project).is_absolute())
    {
        return Err(ValidationError::InvalidProject);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Delivery {
    Pending {
        reason: String,
    },
    Dispatching,
    Queued,
    /// The paired bridge on `host` saved the message and owns its delivery.
    Forwarded {
        host: String,
    },
    Delivered,
    Held {
        reason: String,
    },
    Refused {
        reason: String,
    },
    Uncertain {
        reason: String,
    },
    /// The user is editing it on the admin page (REQ-046): kept across
    /// restarts, never dispatched or retried, not delivered.
    Paused,
}
pub fn recover_delivery(delivery: &Delivery) -> Delivery {
    match delivery {
        Delivery::Dispatching => Delivery::Uncertain {
            reason: "Service stopped during dispatch; inspect recipient before retrying".into(),
        },
        // A paused message waits for the user, also after a restart (REQ-046).
        Delivery::Paused => Delivery::Paused,
        other => other.clone(),
    }
}
/// What becomes of a message for a local session that is no longer live: the
/// session ended (its process exited, it was closed, or its id was replaced),
/// so the message is refused and never delivered if the id returns (REQ-038).
/// The live sessions that hold its name now are named, as information only:
/// in id order, at most 3 (REQ-038 A-1).
pub fn to_ended_session(name: &str, successors: &[String]) -> Delivery {
    let mut ids = successors.to_vec();
    ids.sort();
    ids.dedup();
    let named = match ids.len() {
        0 => String::new(),
        1 => format!(". A live session has that name now: {}.", ids[0]),
        n => {
            let shown = ids[..n.min(3)].join(", ");
            let more = if n > 3 {
                format!(" and {} more", n - 3)
            } else {
                String::new()
            };
            format!(". Live sessions have that name now: {shown}{more}.")
        }
    };
    Delivery::Refused {
        reason: format!("{name} has ended; not delivered{named}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /* REQ-006: Session addresses preserve provider and reject arbitrary paths. */
    #[test]
    fn resolves_only_explicit_session_addresses() {
        let id = "codex:01a1d465-0b2b-76e2-ac61-2c442c669b71";
        assert_eq!(SessionId::parse(id).unwrap().to_string(), id);
        let agy = "antigravity:01a1d465-0b2b-76e2-ac61-2c442c669b71";
        let parsed_agy = SessionId::parse(agy).unwrap();
        assert_eq!(parsed_agy.provider, Provider::Antigravity);
        assert!(parsed_agy.provider.is_agent());
        assert_eq!(parsed_agy.to_string(), agy);
        assert!(!Provider::User.is_agent());
        assert!(!Provider::Bridge.is_agent());
        for bad in [
            "/tmp/a.sock",
            "codex:../x",
            "claude:unknown",
            "other:01a1d465-0b2b-76e2-ac61-2c442c669b71",
        ] {
            assert!(SessionId::parse(bad).is_err());
        }
    }
    /* REQ-019: The user has an address of its own beside agent sessions. */
    #[test]
    fn parses_user_addresses() {
        let id = "user:01a1d465-0b2b-76e2-ac61-2c442c669b71";
        let parsed = SessionId::parse(id).unwrap();
        assert_eq!(parsed.provider, Provider::User);
        assert_eq!(parsed.to_string(), id);
        assert!(SessionId::parse("user:me").is_err());
    }
    /* REQ-006: Invalid content is rejected before persistence or transport. */
    #[test]
    fn rejects_empty_oversized_and_nul_messages() {
        for bad in [
            String::new(),
            "  \n".into(),
            "a\0b".into(),
            "x".repeat(16001),
        ] {
            assert!(validate_message(&bad).is_err());
        }
        assert!(validate_message("Status?\nPlease reply.").is_ok());
    }
    /* REQ-003: Restart preserves unsent work without duplicating uncertain sends. */
    #[test]
    fn recovers_only_interrupted_dispatch_as_uncertain() {
        assert!(matches!(
            recover_delivery(&Delivery::Dispatching),
            Delivery::Uncertain { .. }
        ));
        for state in [
            Delivery::Pending {
                reason: "offline".into(),
            },
            Delivery::Queued,
            Delivery::Held {
                reason: "approval".into(),
            },
        ] {
            assert_eq!(recover_delivery(&state), state);
        }
    }
    /* REQ-038: A message for an ended session is refused, naming the session. */
    #[test]
    fn refuses_messages_for_ended_sessions() {
        assert_eq!(
            to_ended_session("target", &[]),
            Delivery::Refused {
                reason: "target has ended; not delivered".into()
            }
        );
    }
    /* REQ-038: A-1 AC-1: the refusal names the live sessions holding the
    ended session's name: one, several in id order, at most 3 and the rest
    counted; it never asks for a resend. */
    #[test]
    fn names_the_live_successors_of_an_ended_session() {
        let reason = |ids: &[&str]| match to_ended_session(
            "dev",
            &ids.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        ) {
            Delivery::Refused { reason } => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            reason(&["claude:b"]),
            "dev has ended; not delivered. A live session has that name now: claude:b."
        );
        assert_eq!(
            reason(&["codex:c", "claude:b", "claude:b"]),
            "dev has ended; not delivered. Live sessions have that name now: claude:b, codex:c."
        );
        assert_eq!(
            reason(&["d", "a", "c", "b"]),
            "dev has ended; not delivered. Live sessions have that name now: a, b, c and 1 more."
        );
        assert!(!reason(&["a"]).to_lowercase().contains("resend"));
    }
}
