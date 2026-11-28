# REQ-050: No stall on a slow start, requirements detail

Status: approved by master (#15, now board #4). Register entry:
[requirements.md](requirements.md) REQ-050. Source: architect-1's design note
(problem, change, lock-retry addendum, AC-1..AC-6) and developer-2's patch
(`Never leave a call unanswered while the bridge starts`, which adds the
failed-first-discovery rules, AC-8 and AC-9). The AC numbers match the
annotations already in the code.

## Problem

The daemon bound `control.sock` right after its single-instance lock
(REQ-021) and the history tidy (REQ-039), then spent seconds on startup work
(LAN, usage sampler, sessions load, first discovery and native-peer spawns,
reply routes, tray) before accepting. A connect in that window waited in the
backlog until the client's 10 s "Message read timeout", and `ensure_running`'s
5 s loop treated the bridge as not running and could start a second service.
A first discovery that failed (a Codex scan timing out under load) stopped
the start.

## Required behaviour

- B-1 The daemon binds its control socket only just before its loop
  accepts, after all other startup work; the lock and the history tidy stay
  first. A connect before the bind is refused at once.
- B-2 A client (CLI, MCP) whose probe fails while the daemon's lock is held
  probes every 100 ms for up to 30 s, never starts a service, and then fails
  with "The bridge is still starting after 30 s; inspect daemon.stderr.log".
- B-3 With no lock held: an unsupervised client fails at once with the
  existing "No bridge is running ..." text; a supervised one starts the
  service and polls up to 30 s (was 5 s), then fails with "Bridge did not
  recover within 30 seconds; inspect daemon.stderr.log".
- B-4 Checking the lock opens the existing file read-only, never creates it,
  and releases it at once; a missing file is not held.
- B-5 A starting daemon retries its lock every 50 ms for up to 1 s before
  "Another session-bridge daemon is running", so a client's check never
  stops a start; a real second daemon is still refused, within about 1 s.
- B-6 A failed first discovery is logged ("Session discovery failed at
  start; the next pass retries") and the next pass retries it, as a failed
  pass in the loop does; the start continues.
- B-7 Until a discovery has succeeded, no pending message is refused as sent
  to an ended session (REQ-038): an empty list says nothing about who ended.
- B-8 The client's 10 s frame read timeout and the wire format are
  unchanged. A debug-build hook (`SESSION_BRIDGE_TEST_START_DELAY_MS`) delays
  the bind for tests; release builds compile it out.

## Acceptance criteria (`/* REQ-050: ... */`)

1. AC-1: With a 3 s start delay, `session-bridge status` started at once
   after the daemon succeeds when the bridge is up and never reports
   "Message read timeout".
2. AC-2: Until the bridge accepts, a raw connect to `control.sock` fails
   within 100 ms.
3. AC-3: A second daemon on the same state folder is refused by the lock
   during and after startup (REQ-021 unchanged).
4. AC-4: `lock_held` is false for a missing file (which is not created),
   true while another handle holds the lock, false after it is released.
5. AC-5: `ensure_running` with a held lock and no socket waits and then
   fails with the "still starting" text without starting a service;
   unsupervised with no lock it fails at once with the existing text.
6. AC-6: The lock is taken and the history tidied before the socket exists:
   the socket file is absent while the hook delays.
7. AC-7: A loop that takes and releases the lock while a daemon starts does
   not stop the start; a daemon beside a running one is still refused.
8. AC-8: With a first discovery that fails (Claude's sessions folder is a
   file), the daemon starts, logs the failure, and lists the session once a
   later pass can discover it.
9. AC-9: After a start whose first discovery failed, a message saved for a
   live session stays `pending` (not `refused`) and is delivered once a
   discovery finds the session.

## Trace

| AC | Test | Where |
|---|---|---|
| AC-1, AC-2, AC-3, AC-6 | one test, annotated "AC-1, AC-2, AC-3, AC-6" | `tests/control.rs` (developer-2's patch) |
| AC-4 | `lock_held` unit test | `src/platform.rs:45` (shared tree) |
| AC-5 | `waits_for_a_starting_bridge_and_starts_none` | `src/client.rs` (patch) |
| AC-7 | `a_lock_check_during_start_does_not_stop_it` | `tests/control.rs` (patch) |
| AC-8 | `a_failed_first_discovery_is_retried_not_fatal` | `tests/control.rs` (patch) |
| AC-9 | `a_failed_first_discovery_refuses_no_pending_message` (also REQ-038) | `tests/control.rs` (patch) |

The AC-7..AC-9 tests carry `REQ-050` without an AC number; adding "AC-7",
"AC-8" and "AC-9" to their annotations when the patch lands makes the trace
exact. Real-flow check: qa-1's slow-start run (board #4).
