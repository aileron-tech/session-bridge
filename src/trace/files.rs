//! Reading a project for the trace (REQ-044): the files git tracks, and
//! whether a current code graph exists. Read only: nothing in the project
//! folder is written; git runs there only to list files and read HEAD.
//! Only regular files inside the tracked tree are read, each up to
//! `MAX_FILE` bytes: a tracked symlink, FIFO or device is never opened.
use super::{Mode, Scan, scan::scan_file};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long one git command may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
/// The largest file the trace reads; a larger one is skipped.
pub const MAX_FILE: u64 = 4 * 1024 * 1024;

/// The git to run: the system one on macOS, where a LaunchAgent's PATH may
/// not have it; else the one on PATH.
pub fn git_binary() -> PathBuf {
    let system = Path::new("/usr/bin/git");
    if cfg!(target_os = "macos") && system.exists() {
        system.to_owned()
    } else {
        PathBuf::from("git")
    }
}

/// The output of `git <args>` in `folder`, within `GIT_TIMEOUT`; a user's
/// fsmonitor is not started for it.
async fn git(folder: &Path, args: &[&str]) -> Result<std::process::Output> {
    let what = format!("git {}", args.first().copied().unwrap_or_default());
    let run = tokio::process::Command::new(git_binary())
        .arg("-C")
        .arg(folder)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .kill_on_drop(true)
        .output();
    tokio::time::timeout(GIT_TIMEOUT, run)
        .await
        .with_context(|| format!("{what}: timed out after 10 s"))?
        .with_context(|| what.clone())
}

/// The files git tracks in `folder`, relative and `/`-separated, sorted.
pub async fn tracked_files(folder: &Path) -> Result<Vec<String>> {
    let output = git(folder, &["ls-files", "-z"]).await?;
    if !output.status.success() {
        bail!(
            "git ls-files: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let mut files: Vec<String> = output
        .stdout
        .split(|b| *b == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .collect();
    files.sort();
    Ok(files)
}

/// Whether the trace reads `path`: Markdown is not code.
fn is_traced(path: &str) -> bool {
    !path.to_ascii_lowercase().ends_with(".md")
}

/// The text of `path` when it is a regular file (not a symlink, FIFO or
/// device) of at most `MAX_FILE` bytes, valid UTF-8 and not binary.
/// Blocking.
pub fn read_regular(path: &Path) -> Option<String> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let file = open_no_follow(path).ok()?;
    let opened = file.metadata().ok()?;
    if !opened.is_file() || opened.len() > MAX_FILE {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE {
        return None;
    }
    String::from_utf8(bytes).ok().filter(|t| !t.contains('\0'))
}

/// Opens `path` for reading without following a symlink and without
/// waiting on a FIFO, so a path swapped after the check above is refused
/// by the handle's own check instead of blocking or being followed.
#[cfg(unix)]
fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}
#[cfg(not(unix))]
fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// The scan of `files` in `folder`; a file that is gone, not a regular
/// file, too large, not text or not UTF-8 is skipped. Blocking: run it off
/// the event loop.
pub fn scan_files(folder: &Path, files: &[String]) -> Scan {
    Scan::merge(
        files
            .iter()
            .filter(|f| is_traced(f))
            .filter_map(|f| read_regular(&folder.join(f)).map(|text| scan_file(f, &text))),
    )
}

/// The committed text of `path` (HEAD's), none without HEAD, without the
/// file in it, or for anything but a regular file of at most `MAX_FILE`.
pub async fn committed(folder: &Path, path: &str) -> Option<String> {
    let kind = git(folder, &["cat-file", "-t", &format!("HEAD:{path}")])
        .await
        .ok()?;
    if !kind.status.success() || String::from_utf8_lossy(&kind.stdout).trim() != "blob" {
        return None;
    }
    let size = git(folder, &["cat-file", "-s", &format!("HEAD:{path}")])
        .await
        .ok()?;
    let size: u64 = String::from_utf8_lossy(&size.stdout).trim().parse().ok()?;
    if size > MAX_FILE {
        return None;
    }
    let output = git(folder, &["show", &format!("HEAD:{path}")]).await.ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8(output.stdout).ok())
        .flatten()
}

/// The trace's mode for `folder`: graph mode needs `wingbox` and a graph
/// newer than every tracked file; otherwise annotation mode and why.
pub fn mode(folder: &Path, files: &[String], on_path: bool) -> Mode {
    let reason = |r: &str| Mode::Annotation {
        reason: r.to_owned(),
    };
    if !on_path {
        return reason("wingbox not installed");
    }
    let graph = folder.join(".wingbox/index.sexp");
    let Some(built) = modified(&graph) else {
        return reason("no wingbox graph in this project");
    };
    if files
        .iter()
        .any(|f| modified(&folder.join(f)).is_some_and(|m| m > built))
    {
        return reason("the wingbox graph is older than the tracked files");
    }
    // Graph mode comes with the wingbox step of REQ-044 stage 3.
    reason("graph mode is not available yet")
}
fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::symlink_metadata(path).ok()?.modified().ok()
}

/// Whether `wingbox` is on PATH.
pub fn wingbox_on_path() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("wingbox").is_file()))
}

/// The commit HEAD names in `folder`, if any (none before the first commit,
/// or when git fails: the file times still tell a change).
pub async fn head(folder: &Path) -> Option<String> {
    let output = git(folder, &["rev-parse", "HEAD"]).await.ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Each file's size and modification time (nanoseconds since the epoch),
/// zero for one that is gone. Blocking.
pub fn stats(folder: &Path, files: &[String]) -> Vec<(u64, u128)> {
    files
        .iter()
        .map(|f| {
            std::fs::symlink_metadata(folder.join(f))
                .ok()
                .map(|m| {
                    let at = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_nanos());
                    (m.len(), at)
                })
                .unwrap_or((0, 0))
        })
        .collect()
}
