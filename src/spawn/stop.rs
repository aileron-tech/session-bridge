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
}
impl Stoppable {
    /// The process to signal.
    pub(crate) fn pid(&self) -> u32 {
        self.pid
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
/// differ.
pub fn stoppable(
    book: &RoleBook,
    names: &SessionNames,
    target: &Session,
) -> Result<Stoppable, HoldsRoot> {
    if super::holds_root(book, names, &target.session_id, &target.name) {
        return Err(HoldsRoot(target.name.clone()));
    }
    Ok(Stoppable { pid: target.pid })
}
