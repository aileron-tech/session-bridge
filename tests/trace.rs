//! `session-bridge trace` (REQ-044 AC-14..AC-17) on fixture repositories:
//! a git repository in a temporary folder, its register, and the command
//! run in it with no bridge (`--register`).
use std::{fs, path::Path, process::Command};

/// A git repository with `files` tracked (and `untracked` written but not
/// added), in a temporary folder.
fn repo(files: &[(&str, &str)], untracked: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap();
        assert!(status.status.success(), "git {args:?}: {status:?}");
    };
    git(&["init", "-q"]);
    for (path, text) in files.iter().chain(untracked) {
        let full = dir.path().join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }
    let tracked: Vec<&str> = files.iter().map(|(p, _)| *p).collect();
    let mut add = vec!["add", "--"];
    add.extend(tracked);
    git(&add);
    dir
}

/// The trace run in `dir` with `args`: its exit code and output.
fn trace(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .arg("trace")
        .args(args)
        .current_dir(dir)
        .env("HOME", home.path())
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .output()
        .unwrap();
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    )
}

const REGISTER: &str = "\
# Requirements

- REQ-001: Sessions message each other

- REQ-002: A low-level one without a parent
  level: low

- REQ-003: Gone
  status: deprecated

- REQ-004: Kept
";

const GAPPED: &[(&str, &str)] = &[
    ("docs/requirements.md", REGISTER),
    (
        "tests/a.rs",
        "/* REQ-003, REQ-009: old and unknown */\n#[test]\nfn a() {}\n\n#[test]\nfn bare() {}\n\n/* REQ-004 */\n#[test]\nfn kept() {}\n",
    ),
];

/* REQ-044: AC-14 (register): a fixture with the gaps the register can show
(G-1..G-5) fails --check and names each; without --check the exit is 0. */
#[test]
fn check_fails_and_names_each_gap() {
    let dir = repo(GAPPED, &[]);
    let (code, out, err) = trace(
        dir.path(),
        &["--register", "docs/requirements.md", "--check"],
    );
    assert_eq!(code, 1, "{out}{err}");
    for line in [
        "G-1 REQ-001: approved and verified by test, but no test names it",
        "G-2 tests/a.rs:6: test bare names no requirement",
        "G-3 REQ-009 at tests/a.rs:1: REQ-009 is not a requirement",
        "G-4 REQ-003 at tests/a.rs:1: REQ-003 is deprecated",
        "G-5 REQ-002: low level without a parent and not derived",
    ] {
        assert!(out.contains(line), "missing {line:?} in\n{out}");
    }
    let (code, _, _) = trace(dir.path(), &["--register", "docs/requirements.md"]);
    assert_eq!(code, 0, "without --check the trace that was built exits 0");
}

/* REQ-044: AC-14, AC-17: a fixture without gaps passes --check; with
--register no bridge is needed and the report says issues are not
available. */
#[test]
fn a_clean_fixture_passes_without_a_bridge() {
    let dir = repo(
        &[
            (
                "docs/requirements.md",
                "# Requirements\n\n- REQ-001: Sessions message each other\n",
            ),
            ("tests/a.rs", "/* REQ-001 */\n#[test]\nfn a() {}\n"),
        ],
        &[],
    );
    let (code, out, err) = trace(
        dir.path(),
        &["--register", "docs/requirements.md", "--check"],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.starts_with("Trace in annotation mode: "), "{out}");
    assert!(out.contains("Issues not available"), "{out}");
    assert!(out.contains("Gaps: none."), "{out}");
}

/* REQ-044: AC-15: a comment before #[tokio::test] with #[ignore] between is
a test reference; the same comment before a plain function is a code
reference; an untracked file is not read. */
#[test]
fn tests_and_code_are_told_apart() {
    let dir = repo(
        &[
            (
                "docs/requirements.md",
                "# Requirements\n\n- REQ-001: One\n\n- REQ-002: Two\n",
            ),
            (
                "src/lib.rs",
                "/* REQ-001: sends */\n#[tokio::test]\n#[ignore]\nasync fn sends() {}\n\n/* REQ-002: helper */\nfn helper() {}\n",
            ),
        ],
        &[(
            "src/untracked.rs",
            "#[test]\nfn stray() {}\n/* REQ-007 */\n",
        )],
    );
    let (_, out, _) = trace(dir.path(), &["--register", "docs/requirements.md"]);
    assert!(
        out.contains("REQ-001 high approved [test]; tests: src/lib.rs:1"),
        "{out}"
    );
    assert!(
        out.contains("REQ-002 high approved [test]; code: src/lib.rs:6; gaps: G-1"),
        "{out}"
    );
    assert!(
        !out.contains("untracked") && !out.contains("REQ-007"),
        "{out}"
    );
}

/* REQ-044: AC-16: --format md and --format csv hold the same rows; two runs
give identical output. */
#[test]
fn formats_hold_the_same_rows_and_repeat() {
    let dir = repo(GAPPED, &[]);
    let run = |format: &str| {
        trace(
            dir.path(),
            &["--register", "docs/requirements.md", "--format", format],
        )
        .1
    };
    let (md, csv) = (run("md"), run("csv"));
    assert_eq!(md, run("md"));
    assert_eq!(csv, run("csv"));
    let md_rows = md
        .lines()
        .filter(|l| l.starts_with("| gap |") || l.starts_with("| requirement |"))
        .count();
    assert_eq!(md_rows, csv.lines().count() - 1, "{md}\n{csv}");
    assert!(md_rows > 0);
}

/* REQ-044: Trace rules (reading): only regular files of the tracked tree
are read, each up to 4 MiB: a tracked symlink (here to /dev/zero), a FIFO
in place of a tracked file and a 5 MiB file are skipped, and the trace
still ends. */
#[cfg(unix)]
#[test]
fn only_regular_files_are_read() {
    let big = "REQ-777 ".repeat(5 * 1024 * 1024 / 8 + 1);
    let dir = repo(
        &[
            ("docs/requirements.md", "# Requirements\n\n- REQ-001: One\n"),
            ("tests/a.rs", "/* REQ-001 */\n#[test]\nfn a() {}\n"),
            ("src/big.rs", &big),
            ("src/fifo.rs", "// REQ-778\n"),
        ],
        &[],
    );
    std::os::unix::fs::symlink("/dev/zero", dir.path().join("src/zero.rs")).unwrap();
    let added = Command::new("git")
        .arg("-C")
        .arg(dir.path())
        .args(["add", "--", "src/zero.rs"])
        .status()
        .unwrap();
    assert!(added.success());
    fs::remove_file(dir.path().join("src/fifo.rs")).unwrap();
    let made = Command::new("mkfifo")
        .arg(dir.path().join("src/fifo.rs"))
        .status()
        .unwrap();
    assert!(made.success());

    let home = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_session-bridge"))
        .args(["trace", "--register", "docs/requirements.md"])
        .current_dir(dir.path())
        .env("HOME", home.path())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > deadline {
            child.kill().unwrap();
            panic!("the trace did not end");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = child.wait_with_output().unwrap();
    let report = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{report}");
    assert!(report.contains("Gaps: none."), "{report}");
    for skipped in ["REQ-777", "REQ-778", "big.rs", "fifo.rs", "zero.rs"] {
        assert!(!report.contains(skipped), "{skipped} in\n{report}");
    }
}
