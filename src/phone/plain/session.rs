//! Sessions without a certificate (REQ-047 R-1..R-5): opened by an
//! ephemeral exchange signed by both pinned keys, each with its own
//! per-direction keys, a counter that must grow, and the source address it
//! was opened from. 15 minutes idle, 2 hours at most; a pairing older than
//! 30 days opens none. Pure: the caller passes the time.
use super::wire::{self, Direction, SESSION_LEN, Sealed, WireError};
use crate::phone::model::Device;
use std::collections::BTreeMap;
use uuid::Uuid;

pub const IDLE: u64 = 15 * 60;
pub const MAX: u64 = 2 * 60 * 60;
pub const PAIRING_DAYS: u64 = 30;
pub const PAIRING_MAX: u64 = PAIRING_DAYS * 24 * 60 * 60;
/// A challenge is single use and lives 60 s.
pub const CHALLENGE_SECONDS: u64 = 60;
/// Open sessions at once, over all phones.
pub const SESSIONS_MAX: usize = 32;

/// Why a sealed request is refused; the caller then does nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("unknown or ended session")]
    Unknown,
    #[error("request from another address than the session's")]
    Address,
    #[error("counter not greater than the last accepted one")]
    Replayed,
    #[error("this phone's pairing has expired: pair it again")]
    PairingExpired,
    #[error(transparent)]
    Wire(#[from] WireError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub device: Uuid,
    pub k_p2b: [u8; 32],
    pub k_b2p: [u8; 32],
    pub created: u64,
    pub last_used: u64,
    pub last_n: u64,
    pub address: String,
}
impl Session {
    pub fn valid(&self, now: u64) -> bool {
        now < self.created + MAX && now < self.last_used + IDLE
    }
}

/// Whether a pairing may still open sessions (R-5).
pub fn pairing_valid(device: &Device, now: u64) -> bool {
    now < device.paired_at + PAIRING_MAX
}

/// The open sessions by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sessions(BTreeMap<[u8; SESSION_LEN], Session>);
impl Sessions {
    /// Keeps the sessions still valid at `now`.
    pub fn prune(&mut self, now: u64) {
        self.0.retain(|_, s| s.valid(now));
    }
    pub fn insert(&mut self, id: [u8; SESSION_LEN], session: Session, now: u64) -> bool {
        self.prune(now);
        if self.0.len() >= SESSIONS_MAX {
            return false;
        }
        self.0.insert(id, session);
        true
    }
    /// Ends every session of `device`, or all with `None`.
    pub fn end(&mut self, device: Option<Uuid>) {
        self.0.retain(|_, s| device.is_some_and(|d| s.device != d));
    }
    pub fn count(&self, device: Uuid, now: u64) -> usize {
        self.0
            .values()
            .filter(|s| s.device == device && s.valid(now))
            .count()
    }
    /// A sealed request from `address`: the session must be open, from the
    /// same address, its counter greater than the last accepted, then the
    /// AEAD tag and the phone's signature must verify. Only then is the
    /// counter recorded and the session renewed. Returns the plaintext and
    /// the session.
    pub fn accept(
        &mut self,
        sealed: &Sealed,
        phone_pub: &dyn Fn(Uuid) -> Option<Vec<u8>>,
        address: &str,
        now: u64,
    ) -> Result<(Vec<u8>, Session), SessionError> {
        let id = sealed.session.ok_or(SessionError::Unknown)?;
        let session = self
            .0
            .get(&id)
            .filter(|s| s.valid(now))
            .cloned()
            .ok_or(SessionError::Unknown)?;
        if session.address != address {
            return Err(SessionError::Address);
        }
        if sealed.n <= session.last_n {
            return Err(SessionError::Replayed);
        }
        let public = phone_pub(session.device).ok_or(SessionError::Unknown)?;
        let plain = wire::open_signed(&session.k_p2b, &public, Direction::Request, &id, sealed)?;
        let renewed = Session {
            last_n: sealed.n,
            last_used: now,
            ..session
        };
        self.0.insert(id, renewed.clone());
        Ok((plain, renewed))
    }
}

/// The open challenges: single use, 60 s.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Challenges(BTreeMap<[u8; 32], u64>);
impl Challenges {
    pub const MAX: usize = 64;
    /// Adds a challenge; false when too many are open.
    pub fn issue(&mut self, challenge: [u8; 32], now: u64) -> bool {
        self.0
            .retain(|_, at| now.saturating_sub(*at) < CHALLENGE_SECONDS);
        if self.0.len() >= Self::MAX {
            return false;
        }
        self.0.insert(challenge, now);
        true
    }
    /// Uses a challenge up: true when it was open.
    pub fn take(&mut self, challenge: &[u8; 32], now: u64) -> bool {
        self.0
            .remove(challenge)
            .is_some_and(|at| now.saturating_sub(at) < CHALLENGE_SECONDS)
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
