# Working log

## 2026-11-30 - Issue: #119; Release: #121

Implemented declarative project workflows and persistent version-bound issue playbooks
in the existing Workflow/IssueStore owners. Added SVG editing, transactional evidence,
admin recovery and exact-target durable pipeline handoffs. Removed procedural
permission/round-count blockers so authorized independent delivery can continue.
Preserved approval holds, stale-attempt rejection and uncertain-send protection.

Verified affected issues (81), domain (13), workflow service/property (4), phone/MCP
filters, frontend (23), formatting, Clippy and real CDP project save/restart isolation
(9 checks). Counts across filters overlap. See docs/design/119-verification.md for
commands, failure corrections, graph reach and runtime boundaries. No installation
or release publication performed.

### CI correction - Issue: #119; Release: #121

macOS CI run 46431916822 failed the repository register import check (495 passed,
1 failed): REQ-059 was wrapped across lines instead of the established one-line
register format. Joined the entry without changing its words or the judging test.
Original job log retained in .wingbox/ci-macos-141893619095.log. Follow-up CI
verification pending; prior local passes do not imply CI acceptance.

### UI CI correction - Issue: #119; Release: #121

Original UI CI had 79 passes, 2 failures and 11 skips. The new playbook event
list reused .issue-history before the actual lifecycle history. Gave it its own
.playbook__history class while retaining styling; existing QA assertions unchanged.
Direct CDP renderIssueDialog reproduction failed before (created/moved false, two
matches) and passed after (both true, one match). Node syntax and diff checks pass.
Rebuilt embedded UI verification remains with the replacement CI run.

### State-filter CI correction - Issue: #119; Release: #121

CI b36929a passed Windows tests but exposed a macOS issue API regression:
state=["nowhere"] returned an empty page instead of the existing error. Restored
validation against the current workflow and each persisted pinned workflow, including
the no-store case. Existing tests unchanged. cargo test --test issues with one test
thread passed all 7, including the exact failing scenario; original CI failure retained
in .wingbox/ci-macos-b36929a.log. No unrelated source changed.

All-target locked Clippy with warnings denied passed after the state-filter fix.
The rebuilt UI CI job on b36929a completed SUCCESS, confirming the history fix.

### Ended-sender handoff - Issue: #119; Release: #121

Review found the durable dispatcher incorrectly required its original sender to
remain live. Resolve that sender from the bridge's existing private sessions.json
registry while preserving local parent identity and exact project checks. The target
must still be live, assigned to the same pinned generation, and permitted by the
existing role/independence checks; normal Send validation remains authoritative.

Added a deterministic service regression: persist the intent while stopped, end the
sender, restart with the target live, require one receipt with original sender and
exact target, then restart again and require the same message ID. Old source timed
out as expected (.wingbox/119-sender-before-corrected.log). Corrected fixture omission
and private socket-directory setup separately; no production permission relaxation.
Full workflow suite passed 5/5 (.wingbox/119-sender-final.log), including the new case.
All-target locked Clippy with warnings denied passed after this correction.

### Admin recovery handoff - Issue: #119; Release: #121

Review found queue_ready returned early for authenticated admin operations. Record
that origin as the existing internal user actor and dispatch through direct UserSend,
which derives the actual bridge user identity. No peer impersonation, channel or
broadcast fallback. Source/config/generation, exact target, hold and uncertain-send
checks remain unchanged. Update the wire description to state the user-origin path.

New real-service admin_release_hold_notifies_assigned_agent_once failed before the
fix with a missing-notice timeout. Afterward workflow6/6 and delivery-store6/6 pass;
the test makes no agent mutation after release, requires exactly one user-origin
receipt to the assigned peer, and checks the same message ID after restart. The
existing scenario separately asserts the new user resumption intent and its original
peer successor intent. Initial wrong store-test filter selected zero and is not proof.
Logs: .wingbox/119-admin-before.log, 119-admin-after.log, 119-admin-store-final.log.
All-target locked Clippy with warnings denied and formatting passed after the fix.

### Isolated generation regression - Issue: #119; Release: #121

Added a pure retry case that keeps source revision, configuration and target
unchanged, uses current aggregate CAS for both claims, and changes only generation
between the rejected stale claim and accepted current claim. This closes the review
gap where changing source and generation together could mask a missing generation
comparison. Production code unchanged; verification recorded after execution.
Focused delivery suite passed 14/14, including the generation-only case
(.wingbox/119-generation-only.log). Both claims use current CAS; changing only the
generation field changes refusal to acceptance. No source mutation was used.
All-target locked Clippy with warnings denied and formatting also passed.

### Returning recipient reconciliation - Issue: #119; Release: #120

Reviewer found unresolved intents were never revisited when an assigned peer returned.
The regular drain now reconciles unresolved rows against the current roster. Store
resolution is transactional, checks the original source/configuration/generation and
step readiness, preserves sender identity, and queues only the affected step. Stale
intents become superseded; uncertain/dispatching rows remain protected across generations.

The new real-service test failed before with a missing-successor timeout, then the
full workflow suite passed 7/7 after the fix. It restores the same registered peer
without an issue/playbook mutation, verifies one exact-target receipt, unchanged
execution state and no duplicate after restart. Added store regressions for stale
versions, repeated resolution and uncertain/dispatching suppression. Logs retained
under .wingbox/119-unresolved-before.log and 119-unresolved-after.log.
Delivery-store tests passed 8/8; all-target locked Clippy with warnings denied and
formatting passed. Refreshed Wingbox single-threaded after checks; saved reconcile
reach and test-module analysis in .wingbox/119-unresolved-reach.txt and
119-unresolved-test-analysis.txt. No runtime schema or public DTO changes.


## Issue #119 / Release #120: distinguish generated notification origin

The actual native inbox regression first failed because an automatic admin-action
handoff rendered the UserSend header and user reply address. Original runtime
failure: /tmp/sb-119-origin-before/test.log (cargo exit 101, 0 passed, 1 failed).
The prior test's user-origin expectation was incorrect: the user authorized the
playbook action, but did not author the generated text. Its assertion is corrected
separately from the retained fail-first envelope evidence.

A private daemon event now enqueues a project-scoped bridge identity. No public
request variant was added. Native rendering marks machine input explicitly;
public send cannot impersonate that identity or address it. Genuine user messages
retain their existing attribution. Existing handoff version/target checks and
uncertain-delivery behavior are unchanged. Receipt sender metadata survives restart.

Pre-edit Wingbox outputs: /tmp/119-origin-preedit-impact.txt,
/tmp/119-machine-origin-impact.json and /tmp/119-origin-agent-boundaries.txt.
Post-edit graph is stale; exact source checks supplement it. Verification: workflow integration 7 passed; transport 5, domain 6 and discovery
20 unit tests passed; messaging 5, peer-auth 1, issues 7 and requirements 11
service tests passed. cargo fmt --all --check, locked all-target workspace Clippy
with -D warnings, and git diff --check passed. Evidence and coverage limits are
retained in .wingbox/119-machine-origin/. Windows CI and full independent review
remain separate from these local results.
