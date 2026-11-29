//! `session-bridge trace [--check] [--format text|md|csv] [--register <file>]`
//! (REQ-044): the trace of the project in the current directory. With
//! `--register` it reads the requirements from that exported register and
//! needs no bridge (CI); issues are then not available.
use super::{Input, build, files, report};
use crate::requirements::register;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

/// The command line, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub check: bool,
    pub format: report::Format,
    pub register: Option<PathBuf>,
}

pub const USAGE: &str = "trace [--check] [--format text|md|csv] [--register <file>]";

/// The arguments after `trace`. Pure.
pub fn parse(args: &[String]) -> Result<Args> {
    let mut parsed = Args {
        check: false,
        format: report::Format::Text,
        register: None,
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--check" => parsed.check = true,
            "--format" => {
                let value = rest.next().context("--format needs text, md or csv")?;
                parsed.format = report::Format::parse(value)
                    .with_context(|| format!("--format: {value} is not text, md or csv"))?;
            }
            "--register" => {
                let value = rest.next().context("--register needs a file")?;
                parsed.register = Some(PathBuf::from(value));
            }
            other => bail!("{other}: unknown; usage: session-bridge {USAGE}"),
        }
    }
    Ok(parsed)
}

/// The project folder the command runs in, as the shell names it: `PWD`
/// when it is the current directory (a path through a symlink stays as
/// the sessions see it), else the current directory.
pub fn invoked_folder() -> Result<PathBuf> {
    let here = std::env::current_dir().context("the current directory")?;
    let logical = std::env::var_os("PWD")
        .map(PathBuf::from)
        .filter(|pwd| pwd.is_absolute() && same_directory(pwd, &here));
    Ok(logical.unwrap_or(here))
}

/// Whether two paths are one directory: the same device and inode, so a
/// stale or spoofed `PWD` is never used.
#[cfg(unix)]
fn same_directory(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.is_dir() && a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}
#[cfg(not(unix))]
fn same_directory(a: &std::path::Path, b: &std::path::Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// The report and whether `--check` fails, for a register in `folder`.
pub async fn from_register(
    folder: &std::path::Path,
    file: &std::path::Path,
    format: report::Format,
) -> Result<(String, bool)> {
    let text = std::fs::read_to_string(folder.join(file))
        .with_context(|| format!("{}: cannot read", file.display()))?;
    let requirements = register::read(&text).with_context(|| format!("{}", file.display()))?;
    let tracked = files::tracked_files(folder).await?;
    let owned = folder.to_owned();
    let (mode, scan) = tokio::task::spawn_blocking(move || {
        let mode = files::mode(&owned, &tracked, files::wingbox_on_path());
        (mode, files::scan_files(&owned, &tracked))
    })
    .await
    .context("the scan stopped")?;
    let trace = build(
        &Input {
            requirements,
            scan,
            issues: None,
            register_differs: None,
        },
        mode,
    );
    Ok((report::render(&trace, format), trace.fails()))
}
