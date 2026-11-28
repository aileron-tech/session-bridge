//! Pairing without a certificate (REQ-047, protocol v1): one offer at a
//! time. The code and offer are valid 120 s from the QR for P1 (start) and
//! P2 (confirm); one wrong confirmation burns the code. After P2, the phone
//! waits up to 120 s from that confirmation for the user's Accept, then its
//! status is refused and nothing is pinned. Pure: the caller passes the
//! time, the bridge's nonce and keys.
use super::wire::{self, MacLabel, WireError};
use crate::phone::model::{Device, DeviceKey, MAX_DEVICES, OFFER_SECONDS, PhoneBook};
use uuid::Uuid;

/// Why a pairing step is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    #[error("No pairing code is open: show a new one on the laptop")]
    NoOffer,
    #[error("Pairing code expired: show a new one on the laptop")]
    Expired,
    #[error("This pairing code was already used")]
    AlreadyUsed,
    #[error("Wrong confirmation: show a new pairing code on the laptop")]
    BadMac,
    #[error("No phone waits for confirmation")]
    NotConfirmed,
    #[error("At most 5 phones can be paired: unpair one first")]
    TooManyDevices,
    #[error("This phone is already paired")]
    AlreadyPaired,
    #[error(transparent)]
    Wire(#[from] WireError),
}

/// What P1 told the bridge, bound into the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub phone_pub: [u8; 32],
    pub name: String,
    pub address: String,
    pub transcript: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The QR is shown; no phone started yet.
    Waiting,
    /// A phone sent P1; its confirmation (P2) is due.
    Started(Started),
    /// Both MACs verified; the user's Accept is due by `at + 120`.
    Confirmed {
        started: Started,
        at: u64,
    },
    Paired {
        device_id: Uuid,
        started: Started,
    },
    Declined {
        started: Started,
    },
    /// A wrong confirmation burnt the code.
    Failed,
}

/// The open offer: the code's raw bytes never leave the bridge except in
/// the QR's fragment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: Uuid,
    pub code: [u8; wire::CODE_LEN],
    pub created_at: u64,
    pub state: State,
}

/// What the phone sees on `/pair/status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Pending,
    /// The bridge's signature over the pair-ok message.
    Accepted,
    Refused,
}

impl Offer {
    pub fn new(id: Uuid, code: [u8; wire::CODE_LEN], now: u64) -> Self {
        Self {
            id,
            code,
            created_at: now,
            state: State::Waiting,
        }
    }
    fn code_open(&self, now: u64) -> bool {
        now < self.created_at + OFFER_SECONDS
    }
    /// P1: a phone starts with its key, nonce and name. Allowed again before
    /// P2 (a phone that lost the answer starts over); the bridge's nonce is
    /// new each time.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        bridge_pub: &[u8],
        phone_pub: [u8; 32],
        nonce_p: &[u8],
        nonce_b: &[u8],
        name: &str,
        origin: &str,
        address: &str,
        book: &PhoneBook,
        now: u64,
    ) -> Result<Offer, PairError> {
        wire::check_name(name)?;
        match self.state {
            State::Waiting | State::Started(_) => {}
            State::Failed => return Err(PairError::AlreadyUsed),
            _ => return Err(PairError::AlreadyUsed),
        }
        if !self.code_open(now) {
            return Err(PairError::Expired);
        }
        if book.devices.len() >= MAX_DEVICES {
            return Err(PairError::TooManyDevices);
        }
        if book.devices.iter().any(|d| d.key.raw() == phone_pub) {
            return Err(PairError::AlreadyPaired);
        }
        let transcript =
            wire::pair_transcript(bridge_pub, &phone_pub, nonce_p, nonce_b, origin, name);
        Ok(Offer {
            state: State::Started(Started {
                phone_pub,
                name: name.to_owned(),
                address: address.to_owned(),
                transcript,
            }),
            ..self.clone()
        })
    }
    /// P2: the phone's MAC. A wrong one burns the code (the returned offer
    /// is `Failed`); a right one gives the bridge's MAC and the phone waits
    /// for the user.
    pub fn confirm(&self, mac_p: &[u8], now: u64) -> (Offer, Result<[u8; 32], PairError>) {
        let State::Started(started) = &self.state else {
            return (self.clone(), Err(PairError::AlreadyUsed));
        };
        if !self.code_open(now) {
            return (self.clone(), Err(PairError::Expired));
        }
        let kc = match wire::confirm_key(&self.code) {
            Ok(kc) => kc,
            Err(e) => return (self.clone(), Err(e.into())),
        };
        if wire::verify_pair_mac(&kc, MacLabel::Phone, &started.transcript, mac_p).is_err() {
            let burnt = Offer {
                state: State::Failed,
                ..self.clone()
            };
            return (burnt, Err(PairError::BadMac));
        }
        let mac_b = wire::pair_mac(&kc, MacLabel::Bridge, &started.transcript);
        let confirmed = Offer {
            state: State::Confirmed {
                started: started.clone(),
                at: now,
            },
            ..self.clone()
        };
        (confirmed, Ok(mac_b))
    }
    /// The started phone this offer is about, once past P1.
    pub fn started(&self) -> Option<&Started> {
        match &self.state {
            State::Started(s)
            | State::Confirmed { started: s, .. }
            | State::Paired { started: s, .. }
            | State::Declined { started: s } => Some(s),
            _ => None,
        }
    }
    /// P3: the phone polls with its status MAC; a wrong MAC is refused
    /// like an unknown phone.
    pub fn status(&self, status_mac: &[u8], now: u64) -> Status {
        let Some(started) = self.started() else {
            return Status::Refused;
        };
        let verified = wire::confirm_key(&self.code).is_ok_and(|kc| {
            wire::verify_pair_mac(&kc, MacLabel::Status, &started.transcript, status_mac).is_ok()
        });
        if !verified {
            return Status::Refused;
        }
        match &self.state {
            State::Confirmed { at, .. } if now < at + OFFER_SECONDS => Status::Pending,
            State::Paired { .. } => Status::Accepted,
            _ => Status::Refused,
        }
    }
    /// The phone the user is asked about: its name and id, while its accept
    /// is due.
    pub fn waiting_for_user(&self, now: u64) -> Option<&Started> {
        match &self.state {
            State::Confirmed { started, at } if now < at + OFFER_SECONDS => Some(started),
            _ => None,
        }
    }
    /// The user accepted or declined on the laptop. Accepting pins the
    /// phone's key in the book under `device_id`.
    pub fn decide(
        &self,
        accept: bool,
        device_id: Uuid,
        book: &PhoneBook,
        now: u64,
    ) -> Result<(Offer, PhoneBook), PairError> {
        let Some(started) = self.waiting_for_user(now).cloned() else {
            return Err(match self.state {
                State::Confirmed { .. } => PairError::Expired,
                _ => PairError::NotConfirmed,
            });
        };
        if !accept {
            return Ok((
                Offer {
                    state: State::Declined { started },
                    ..self.clone()
                },
                book.clone(),
            ));
        }
        let next = book
            .add(Device {
                id: device_id,
                name: started.name.clone(),
                key: DeviceKey::ed25519(started.phone_pub),
                paired_at: now,
                last_seen: Some(now),
                last_address: Some(started.address.clone()),
                send_as_user: false,
                addresses: Vec::new(),
            })
            .map_err(|e| match e {
                crate::phone::model::PhoneError::TooManyDevices => PairError::TooManyDevices,
                _ => PairError::AlreadyPaired,
            })?;
        Ok((
            Offer {
                state: State::Paired { device_id, started },
                ..self.clone()
            },
            next,
        ))
    }
}

#[cfg(test)]
#[path = "pairing_tests.rs"]
mod tests;
