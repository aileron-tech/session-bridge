//! The data folder's first start (REQ-039). The bridge keeps its config and
//! message history in `~/.session-bridge`; older versions kept everything in
//! the runtime folder. When the data folder does not exist yet, the config
//! files and folders are copied from the old folder and the history starts
//! empty: no message is carried over (the user's choice). The old folder is
//! never changed. Infrastructure: files only.
use crate::{platform, store::Store};
use anyhow::{Context, Result};
use std::{fs, path::Path};

/// Config files carried over: an allowlist, so runtime files (socket, lock,
/// logs) and the old per-message files never move.
pub const CONFIG_FILES: &[&str] = &[
    "user.json",
    "channels.json",
    "schedules.json",
    "schedule_runs.json",
    "steered.json",
    "spawn.json",
    "roles.json",
    "remotes.json",
    "names.json",
    "sessions.json",
    "network.json",
    "phones.json",
    "phone-ca.json",
    "phone-identity.json",
];
/// Config folders carried over with everything in them.
pub const CONFIG_DIRS: &[&str] = &["roles", "network", "peers", "routes"];

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The data folder exists: nothing was done.
    Present,
    /// No old folder: the data folder starts empty.
    Fresh,
    /// Config files copied; the history starts empty.
    Copied { files: usize },
}

/// Prepares `data` from the `old` folder on the first start. The copy is
/// built beside `data`, every file and folder in it synced, and renamed into
/// place, so a crash leaves no half data folder; the next start builds it
/// again.
pub fn prepare(old: &Path, data: &Path) -> Result<Outcome> {
    if fs::symlink_metadata(data).is_ok() {
        return Ok(Outcome::Present);
    }
    if !old.is_dir() || !has_data(old) {
        return Ok(Outcome::Fresh);
    }
    let name = data
        .file_name()
        .context("The data folder has no name")?
        .to_string_lossy();
    let staging = data.with_file_name(format!("{name}.migrating"));
    if fs::symlink_metadata(&staging).is_ok() {
        // A copy an earlier start did not finish.
        fs::remove_dir_all(&staging).with_context(|| format!("Removing {}", staging.display()))?;
    }
    platform::ensure_private_dir(&staging)?;
    let mut files = 0;
    for name in CONFIG_FILES {
        let from = old.join(name);
        match fs::symlink_metadata(&from) {
            Ok(m) if m.is_file() => {
                copy_file(&from, &staging.join(name))?;
                files += 1;
            }
            Ok(_) => eprintln!("Not copied (not a file): {}", from.display()),
            Err(_) => {}
        }
    }
    for name in CONFIG_DIRS {
        let from = old.join(name);
        if fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir()) {
            files += copy_dir(&from, &staging.join(name))?;
        }
    }
    Store::open(staging.clone())?;
    platform::sync_dir(&staging)?;
    fs::rename(&staging, data)
        .with_context(|| format!("Moving {} to {}", staging.display(), data.display()))?;
    if let Some(parent) = data.parent() {
        platform::sync_dir(parent)?;
    }
    Ok(Outcome::Copied { files })
}

/// Whether the old folder holds a config entry to carry (a new install's
/// runtime folder holds none).
fn has_data(old: &Path) -> bool {
    CONFIG_FILES
        .iter()
        .chain(CONFIG_DIRS)
        .any(|name| fs::symlink_metadata(old.join(name)).is_ok())
}

fn copy_file(from: &Path, to: &Path) -> Result<()> {
    fs::copy(from, to).with_context(|| format!("Copying {}", from.display()))?;
    platform::set_mode(to, 0o600)?;
    // Opened for writing: Windows flushes only a handle with write access.
    fs::OpenOptions::new()
        .write(true)
        .open(to)
        .and_then(|f| f.sync_all())
        .with_context(|| format!("Syncing {}", to.display()))?;
    Ok(())
}

/// Copies regular files and folders; links are never followed (logged).
fn copy_dir(from: &Path, to: &Path) -> Result<usize> {
    platform::ensure_private_dir(to)?;
    let mut files = 0;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_file() {
            copy_file(&entry.path(), &target)?;
            files += 1;
        } else if kind.is_dir() {
            files += copy_dir(&entry.path(), &target)?;
        } else {
            eprintln!(
                "Not copied (not a file or folder): {}",
                entry.path().display()
            );
        }
    }
    platform::sync_dir(to)?;
    Ok(files)
}

#[cfg(test)]
#[path = "migrate_tests.rs"]
mod tests;
