//! The proof that the bridge may end a session's process (REQ-057). Pure.
//!
//! [`process::terminate`](super::process::terminate) signals only a
//! [`Stoppable`], and [`stoppable`] is the only way to make one: it answers
//! "does this session hold root?" itself, so no path signals a root session
//! without the check. This module is a leaf (no child modules) and the pid is
//! private, so nothing else in the crate can build the value.
use crate::{discovery::Session, roles::RoleBook};

use super::SessionNames;

/// A session's process that the bridge may end: it does not hold root.
#[derive(Debug, PartialEq, Eq)]
pub struct Stoppable {
    pid: u32,
    client: bool,
}
impl Stoppable {
    /// The process to signal.
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }
    /// Whether that process is the session's own Codex client of the app
    /// server (#82), not the session's own process.
    pub(crate) fn is_client(&self) -> bool {
        self.client
    }
    /// Whether the signal goes to the process's job group, given the
    /// group's id (`pgid`): only for a client that leads its own group
    /// (#82). An npm install runs a `node` shim that starts the native
    /// Codex as its child, which would outlive the shim. Never a group the
    /// process only belongs to (a shell's, the bridge's, the app server's).
    /// Unix only: job groups are what kill(2) signals.
    #[cfg(unix)]
    pub(crate) fn ends_group(&self, pgid: Option<u32>) -> bool {
        self.client && pgid == Some(self.pid)
    }
}

/// The one refusal for closing or restarting a session that holds root.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0} holds root; the bridge does not close or restart it")]
pub struct HoldsRoot(pub String);

/// `target` as a process the bridge may end, or [`HoldsRoot`] when it holds
/// root as [`super::holds_root`] defines it (REQ-028). The pid to signal is
/// chosen here, after the check on the same session. The shared-process and
/// app-server checks stay with the callers (close and restart), whose texts
/// differ. A Codex session on the app server is ended by its own live
/// client (#82, `client_pid`), never by the app server's pid.
pub fn stoppable(
    book: &RoleBook,
    names: &SessionNames,
    target: &Session,
) -> Result<Stoppable, HoldsRoot> {
    if super::holds_root(book, names, &target.session_id, &target.name) {
        return Err(HoldsRoot(target.name.clone()));
    }
    Ok(match target.client_pid {
        Some(client) => Stoppable {
            pid: client,
            client: true,
        },
        None => Stoppable {
            pid: target.pid,
            client: false,
        },
    })
}

/// Whether ending `proof`'s process would end another of `sessions`, or is
/// no real process: a shared Codex app server carries several sessions.
/// A session's own client counts as its process (#82).
pub fn is_shared(proof: &Stoppable, sessions: &[Session]) -> bool {
    proof.pid <= 1
        || sessions
            .iter()
            .filter(|s| s.pid == proof.pid || s.client_pid == Some(proof.pid))
            .count()
            != 1
}
