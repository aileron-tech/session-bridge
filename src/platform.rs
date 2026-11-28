//! Operating-system adapters: local IPC endpoints, process identity, private
//! files, and termination signals. Unix uses owner-only Unix sockets; Windows
//! uses named pipes restricted to the current user.
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// Whether another process holds the lock file at `path` (REQ-050): a
/// non-blocking try that never creates the file. A missing file, or any
/// error other than "held", is not held (logged).
pub fn lock_held(path: &std::path::Path) -> bool {
    use fs2::FileExt;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(e) => {
            eprintln!("Cannot read {}: {e}", path.display());
            return false;
        }
    };
    match file.try_lock_exclusive() {
        Ok(()) => {
            if let Err(e) = FileExt::unlock(&file) {
                eprintln!("Cannot release {}: {e}", path.display());
            }
            false
        }
        Err(e) if e.kind() == fs2::lock_contended_error().kind() => true,
        Err(e) => {
            eprintln!("Cannot test {}: {e}", path.display());
            false
        }
    }
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    /* REQ-050: AC-4: a missing lock file is not held and is not created;
    a lock another handle holds is held; after its release it is not. */
    #[test]
    fn tells_whether_the_lock_is_held() {
        use fs2::FileExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("daemon.lock");
        assert!(!lock_held(&path));
        assert!(!path.exists(), "never created");
        let holder = std::fs::File::create(&path).unwrap();
        assert!(!lock_held(&path));
        holder.try_lock_exclusive().unwrap();
        assert!(lock_held(&path));
        FileExt::unlock(&holder).unwrap();
        assert!(!lock_held(&path));
    }
}
