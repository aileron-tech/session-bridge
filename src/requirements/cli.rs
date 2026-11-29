//! `session-bridge requirements export [--out <file>]` and `requirements
//! import <file>` (REQ-044 AC-6..AC-9, D-4): the project's store as a
//! Markdown register, for review and baselines in git. The bridge never
//! writes into a source tree: export prints, and only this command writes
//! `--out`; import reads the file here and sends its text.
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The command line after `requirements`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Export { out: Option<PathBuf> },
    Import { file: PathBuf },
}

pub const USAGE: &str = "requirements export [--out <file>] | requirements import <file>";

/// The arguments after `requirements`. Pure.
pub fn parse(args: &[String]) -> Result<Command> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["export"] => Ok(Command::Export { out: None }),
        ["export", "--out", file] => Ok(Command::Export {
            out: Some(PathBuf::from(file)),
        }),
        ["import", file] if !file.starts_with('-') => Ok(Command::Import {
            file: PathBuf::from(file),
        }),
        _ => bail!("usage: session-bridge {USAGE}"),
    }
}

/// Writes `text` to `path` atomically: a temporary file beside it, synced,
/// then renamed over it, so a reader never sees half a register.
pub fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let name = path
        .file_name()
        .with_context(|| format!("{}: not a file name", path.display()))?;
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_owned(),
        _ => PathBuf::from("."),
    };
    let temp = dir.join(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let written = (|| -> Result<()> {
        // A new file only: a path already there (a symlink included) fails
        // instead of being followed or truncated.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .with_context(|| format!("{}: cannot write", temp.display()))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
            .with_context(|| format!("{}: cannot replace", path.display()))?;
        // The rename itself is durable once the directory is synced.
        crate::platform::sync_dir(&dir).with_context(|| format!("{}: cannot sync", dir.display()))
    })();
    // Leave no temporary file of ours behind (one we did not create, such as
    // a symlink already at the name, is not ours); the error says what failed.
    if written.is_err() && created(&temp) {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Whether `temp` is a regular file (ours), not a symlink someone left.
fn created(temp: &Path) -> bool {
    temp.symlink_metadata().is_ok_and(|m| m.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    /* REQ-044: AC-6, AC-9: the command line: export prints, or writes the
    file named by --out; import takes one file; anything else shows the
    usage. */
    #[test]
    fn the_command_line_is_parsed() {
        assert_eq!(
            parse(&args(&["export"])).unwrap(),
            Command::Export { out: None }
        );
        assert_eq!(
            parse(&args(&["export", "--out", "docs/requirements.md"])).unwrap(),
            Command::Export {
                out: Some("docs/requirements.md".into())
            }
        );
        assert_eq!(
            parse(&args(&["import", "docs/requirements.md"])).unwrap(),
            Command::Import {
                file: "docs/requirements.md".into()
            }
        );
        for bad in [
            &["export", "--out"][..],
            &["import"],
            &["import", "--x"],
            &["delete"],
            &[],
        ] {
            assert!(
                parse(&args(bad))
                    .unwrap_err()
                    .to_string()
                    .starts_with("usage:"),
                "{bad:?}"
            );
        }
    }

    /* REQ-044: AC-6: --out replaces the file whole and leaves no temporary
    file; a path already at the temporary name (a symlink here) is never
    followed. */
    #[test]
    fn the_file_is_written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("requirements.md");
        std::fs::write(&path, "old").unwrap();
        write_atomic(&path, "# Requirements\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Requirements\n");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["requirements.md"]);

        #[cfg(unix)]
        {
            let target = dir.path().join("elsewhere");
            std::fs::write(&target, "keep").unwrap();
            let temp = dir
                .path()
                .join(format!(".requirements.md.{}.tmp", std::process::id()));
            std::os::unix::fs::symlink(&target, &temp).unwrap();
            assert!(write_atomic(&path, "new").is_err());
            assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Requirements\n");
            assert!(
                temp.symlink_metadata().is_ok(),
                "the symlink is not ours to remove"
            );
        }
    }
}
