# Issue #181 / Release #180: queue capacity diagnosis

Release goal: improve delivery diagnostics and regression coverage. This is a
read-only diagnosis of released bridge revision `3d55bfc5210791ba6fa79c81872d0d6535886f69`.

## Recorded event

The saved `.scratch/issue-67-release/settings-before/status.json`, lines
343-356 in the original workspace, records message
`ed531984-f3de-4ade-bdec-20da6c4afdfd`, created at Unix time `1796261852`,
from the previous project manager to the root session. Its delivery is
`uncertain`, with this reason:

```text
Native Codex queue exited exit status: 1: Error: failed to queue session message: thread/queue/add failed: queue cannot contain more than 100 submissions (code -32600)
```

This is a CLI failure observation, not a direct socket response captured by
the bridge. It was saved before the 0.8.7 install. `codex --version` now
reports `codex-cli 0.173.0`; the version of the process that produced the
historical receipt was not independently established. No message was sent,
retried, removed, or reproduced for this investigation.

## Source and boundaries

- `src/codex_sessions.rs:21-82`: CLI spawn failure is pending; nonzero exit,
  lost output, and timeout are uncertain. A nonzero exit alone does not prove
  whether a submission was accepted.
- `src/daemon.rs:3453-3508`: a tracked attempt is persisted before dispatch.
  The released socket path falls back to the CLI only on `BeforeSend`.
  `src/codex_wake.rs:313-360` maps socket errors and lost answers to uncertain;
  successful queue acceptance requires matching attempt ID and exact input.
- `src/domain.rs:105-112` turns interrupted dispatch into uncertain on restart.
  `src/daemon.rs:2015-2066` can reconcile a tracked queued or uncertain attempt
  using an exact native receipt. Queue absence alone is not delivery proof.
- `src/channel.rs:412-417` and `src/daemon/channel.rs:363-371` reduce each
  recipient's delivery to a state word in `read_channel`; the saved reason is
  absent. The admin page renders the reason (`src/admin/admin.js:798-824`).
  `list_sessions` returns up to ten receipts belonging to the caller
  (`src/daemon.rs:2506-2520`). Thus the sender can see recent reasons, but a
  channel reader cannot identify capacity from the channel tool alone.
- Codex's tagged 0.173.0 [`queued_items.rs`](https://github.com/openai/codex/blob/rust-v0.173.0/codex-rs/state/src/runtime/queued_items.rs)
  performs a conditional insert below the per-thread maximum; its
  [`queue_store.rs`](https://github.com/openai/codex/blob/rust-v0.173.0/codex-rs/thread-store/src/queue_store.rs)
  maps a missing inserted row to the capacity error. Its
  [capacity test](https://github.com/openai/codex/blob/rust-v0.173.0/codex-rs/app-server/tests/suite/v2/thread_queue.rs)
  checks the error after 100 inserts. This establishes the source behavior for
  that tag, not the historical process version or arbitrary CLI errors.

## Minimal proposed contract for review

Keep the existing `recipients[].delivery` string and add optional
`recipients[].reason: string` to `read_channel` structured results when the
underlying delivery has a reason. Example:

```json
{"name":"session-bridge-root","id":"codex:...","delivery":"uncertain","reason":"Native Codex queue exited exit status: 1: ..."}
```

Omit `reason` for states without one; do not introduce a new state, retry, or
fallback. Apply the same control-character and output-length treatment used
for channel text, and show the reason in the human-readable table as well.
This is an additive public output change proposed for decision, not an
implemented or agreed contract. Check whether reasons may reveal information
that the existing channel visibility policy should restrict before shipping.

Implementation checks should exercise a channel result with multiple
recipients, including a capacity reason and a recipient without a reason;
assert structured JSON and table escaping and sanitization. Run affected
channel tests and the existing Codex tests for CLI errors, lost responses,
restart recovery, and positive receipts. Confirm a queue error triggers no
automatic fallback or resend. Do not claim existing tests were run here.

## Investigation commands and limits

`git rev-parse --show-toplevel`, `git status --short --branch`, and
`git log -1 --oneline github/main` identified a dirty shared checkout and the
released base. `wingbox quick 'codex delivery'`, `wingbox search 'queue'`,
and `wingbox quick channel` stalled in stale-graph refresh and were cancelled;
no usable graph answer resulted. `git grep` on literal protocol/error strings
and `git show github/main:<path>` supplied exact released source; cross-repo
source was checked manually at the linked Codex tag. `sed -n '340,362p'
.scratch/issue-67-release/settings-before/status.json` inspected the saved
receipt. Tests, native reproduction, and original runtime provenance remain
unverified. The dirty shared checkout and protected sessions were untouched.
