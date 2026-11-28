//! No-certificate mode's state (REQ-047): the bridge's Ed25519 key (kept in
//! `phone-plain-key.json`, owner-only, so paired phones keep verifying it
//! across restarts), the open pairing offer, sessions and challenges.
use super::{
    pairing,
    session::{Challenges, Sessions},
};
use crate::phone::service::lock;
use anyhow::{Context, Result};
use ring::{rand::SystemRandom, signature::Ed25519KeyPair};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Serialize, Deserialize)]
struct KeyFile {
    /// The key pair as PKCS#8, base64url.
    pkcs8: String,
}

/// The bridge's key and its public half.
pub struct Identity {
    pub pair: Ed25519KeyPair,
    pub public: Vec<u8>,
}

pub struct PlainState {
    key_file: PathBuf,
    identity: Mutex<Option<Arc<Identity>>>,
    pub offer: Mutex<Option<pairing::Offer>>,
    pub sessions: Mutex<Sessions>,
    pub challenges: Mutex<Challenges>,
}
impl PlainState {
    pub fn new(state: &Path) -> Self {
        Self {
            key_file: state.join("phone-plain-key.json"),
            identity: Mutex::new(None),
            offer: Mutex::new(None),
            sessions: Mutex::default(),
            challenges: Mutex::default(),
        }
    }
    /// The bridge's key, made on first use.
    pub fn identity(&self) -> Result<Arc<Identity>> {
        let mut identity = lock(&self.identity);
        if let Some(known) = identity.as_ref() {
            return Ok(known.clone());
        }
        let pkcs8 = if self.key_file.exists() {
            let saved: KeyFile = crate::store::read_json(&self.key_file)?;
            super::wire::parse_b64u(&saved.pkcs8)
                .map_err(|e| anyhow::anyhow!("{}: {e}", self.key_file.display()))?
        } else {
            let made = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| anyhow::anyhow!("No system randomness for the phone key"))?;
            crate::store::write_json(
                &self.key_file,
                &KeyFile {
                    pkcs8: super::wire::b64u(made.as_ref()),
                },
            )?;
            made.as_ref().to_vec()
        };
        let pair = Ed25519KeyPair::from_pkcs8(&pkcs8)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .with_context(|| format!("Unreadable phone key {}", self.key_file.display()))?;
        let public = {
            use ring::signature::KeyPair;
            pair.public_key().as_ref().to_vec()
        };
        let made = Arc::new(Identity { pair, public });
        *identity = Some(made.clone());
        Ok(made)
    }
    /// The bridge fingerprint the QR carries.
    pub fn fingerprint(&self) -> Result<String> {
        Ok(super::wire::fingerprint(&self.identity()?.public))
    }
    /// Ends the sessions of `device`, or every session.
    pub fn end_sessions(&self, device: Option<uuid::Uuid>) {
        lock(&self.sessions).end(device);
    }
}
