# Issue #180 / Release #180: 0.8.8 source manifest

Base: `3d55bfc5210791ba6fa79c81872d0d6535886f69` (released 0.8.7).
The integrated files below match the named source commit byte-for-byte.

| Issue | Source commit | Integrated files |
| --- | --- | --- |
| #181 | `62d8680` | `docs/design/181-queue-capacity-diagnosis.md` |
| #93 | `3181601` | `tests/phone_plain.rs` |
| #109 | `ed7e05e`, then `99a19691` | `.github/scripts/ci_suite_inventory.py`, `.github/scripts/ci_suite_inventory_test.py`, `.github/workflows/ci.yml` at `99a19691` |
| #88 | `fcbf1fb` | `examples/qa_tls_refuser.rs`, `qa/domains/phones.ts` |
| #174 | `f20f55f` | `docs/design/174-keyboard-scroll-diagnosis.md` |
| #183 | `11b08b3`, then `9dda62a` | `src/install/launchd.rs` at `9dda62a` |

`LOG.md` preserves each source commit's appended issue entries. Release
metadata updates `Cargo.toml`, `Cargo.lock`, and `CHANGELOG.md` to 0.8.8;
the release section includes the user-facing macOS stop and uninstall fix. The source requirement register
does not yet contain `REQ-063`, named in the #109 test. The live registry has
the requirement linked to #109 in draft status; the root's exported snapshot
has SHA256 `fa99aeec90f8942ac9063f749ac5d121cbcbe84ddabcbf7b7105cd9afa8b7f20`.
The committed register is a stale snapshot and remains read-only.

The source manifest itself is part of the integrated commit. Individual
frozen patches and validation artifacts remain in their issue checkouts.

## Issue #183 evidence

CI run 47025799817, installer job 143978347044, failed when stop reported
success but an immediate launchctl print still found the service. The first
correction was `11b08b3`. Independent review identified that a hanging
launchctl child could outlive the retry bound; `9dda62a` applies one deadline
to bootout and print and terminates and reaps a timed-out child. Independent
review accepted that revision with a bounded source verdict; compiler
provenance for the independently replayed test binary was not attested.
The original CI failure remains a failure. The author verified five focused
launchd tests, two temporary-home isolation tests, formatting and Clippy.
The synthetic test-first failures were compile failures, not runtime REDs.
Corrected hosted installer CI and installed-service verification are pending.

## Proposed installed verification

After the release workflow has attached both macOS assets and SHA256SUMS,
verify their hashes, check that 0.8.7 discovers 0.8.8, install through the
normal updater, and verify version and unchanged user settings. For the
headless trust-hint check, use a checkout of the exact integrated source,
with Bun, Cargo, Chrome, and a private LAN address. Set `SB_BIN` to the
installed binary and `QA_OUT` to an existing empty evidence directory, then
run `QA_LAN=1 QA_DRIVER=cdp bun qa/run.ts phones.trust.hint`. The harness
starts and cleans up its own isolated bridge, and the QA action builds the
Rustls example from that source checkout. Record the installed binary and
helper hashes; the helper is not a shipped product executable. These are
proposed release checks, not a claim that publication or installation occurred.

For a macOS Intel installation, after `v0.8.8` is published, a concrete
verification sequence is below. `SB_ARTIFACTS` and `SB_QA_OUT` are distinct
existing evidence directories, `SB_QA_TARGET` is a separate Cargo target
directory, and `SB_BIN` is the installed executable's absolute path. For Apple
Silicon use `aarch64-apple-darwin` in the `cmp` path.
Capture the existing native settings before the update and compare the same
settings afterward; do not infer settings preservation from a binary hash.

```sh
gh release download v0.8.8 --repo aileron-tech/session-bridge --pattern 'session-bridge-*' --pattern SHA256SUMS --dir "$SB_ARTIFACTS"
(cd "$SB_ARTIFACTS" && shasum -a 256 -c SHA256SUMS)
/Users/alexeus/aileron/session-bridge/.scratch/release-088-delivery/session-bridge-0.8.7 update --check
cmp "$SB_BIN" "$SB_ARTIFACTS/session-bridge-x86_64-apple-darwin"
QA_LAN=1 QA_DRIVER=cdp CARGO_TARGET_DIR="$SB_QA_TARGET" SB_BIN="$SB_BIN" QA_OUT="$SB_QA_OUT" bun qa/run.ts phones.trust.hint
shasum -a 256 "$SB_BIN" "$SB_QA_TARGET/debug/examples/qa_tls_refuser"
```

Run the `cmp` and QA after the authorized updater installation, not before.
Record the update-check output, asset verification, settings comparison, QA
report, and both hashes against the published tag and exact source revision.
