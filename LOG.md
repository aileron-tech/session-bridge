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

## Issue #128 / Release #120: single assignment and active release

Implementation in the isolated assigned-pipeline worktree from f6bd667.
REQ-060 replaces current assignment inputs with assigned, resolves native identity
at the existing boundary, and keeps legacy stage provenance during an atomic
upgrade with a private recovery copy. Active release selection reuses release
rows; future assignments are excluded from execution/WIP. Verification ongoing.

Fail-first wire regression on frozen f6bd667 source failed as expected: mixed
legacy assignment writes were accepted. Baseline cargo test --locked --lib
assignment_contract_tests exited 101 with 0 passed, 1 failed. Combined checks
and affected service tests are not yet terminal; no implementation PASS claimed.


REQ-060 verification update: affected issue unit checks passed 114/114, including
the new historical developer regression. The original regression failed before
the correction (/tmp/128-independence-before.log): recording a new developer
incorrectly let the previous developer review. Native historical developer IDs
now remain excluded; unresolved legacy author names cannot be guessed from a new
display name or erased by unrelated assignment history.

Real-service issues 7/7, requirements 11/11 and working-on 1/1 passed through
isolated daemons/admin/control/MCP boundaries. Role fixtures explicitly provision
missing roles; role notices are counted separately from pipeline handoffs.
Original failing runs and documented fixture corrections are retained under
/tmp/sb-128-service-checks* and .wingbox/test-corrections. Workflow and final lint
results follow in the completed handoff; these lines do not claim those checks.

Final local checks for Issue #128 / Release #120: workflow service 7/7 passed;
affected issue units passed 114/114 again after four fixture-only Clippy
corrections. cargo clippy --locked --workspace --all-targets -- -D warnings
passed (40.05s); cargo fmt --all -- --check and git diff --check passed.
Terminal results: /tmp/sb-128-lint-correction/results.json and
/tmp/sb-128-final-checks/results.json. No installed runtime, integrated UI129,
native acceptance, release integration or publication is claimed.

### Issue #128 / Release #120: exact wire assertions and Windows test repair

Added direct serializer assertions for detail assigned:null versus omitted
Card/IssueRow/ListRow fields, native-ID values, release-version strings and no
current legacy assignment keys. Move-assignment parsing now has explicit
omitted/null/string round-trip and legacy-only/mixed-key rejection assertions.
Focused issue tests passed 15/15 (/tmp/128-output-contract-tests.log).

Windows CI job142005019508 at b35924d failed compilation because two phone
assertions referenced the Unix-only plain module. The original failure is
preserved in /tmp/128-windows-ci.log. Those two assertions now share the module's
not(windows) condition; cross-platform encrypted-phone refusal assertions remain.
Affected phone checks passed 2/2 locally; all-target Clippy with warnings denied
and formatting passed (/tmp/sb-128-contract-checks/results.json). Production code
is unchanged. Corrected Windows CI remains to run.


## Issue #128 / Release #120: preserve strict request boundary test intent

CI run 46464899858 failed on macOS and Windows because two older tests expected
unknown/internal fields to deserialize successfully. Strict request decoding now
rejects them before dispatch. The spawn test retains unknown_fields helper coverage
and adds decoding refusal; phone attachment tests reject wire-supplied internal
paths and retain valid attachment-ID and empty internal-path assertions.
Original CI errors are preserved in .wingbox/128-verification/migration-correction/ci-before.log.
Admin tests 11/11 and phone allow tests 17/17 passed; formatting and locked
all-target workspace Clippy with warnings denied passed. No production decoding
rule was relaxed to make the checks pass.


## Issue #128 / Release #120: preserve unresolved legacy migration access

The new two-slot migration test failed at runtime (exit 101) because distinct raw
display names were treated as trustworthy conflicting identities. Migration now
keeps an unresolved declared slot unassigned and retains raw history, while
conflicting exact native IDs still roll back schema and data atomically. The
previous conflict fixture's display names were incorrect evidence of identity;
its fixture now uses two different native IDs with rollback assertions unchanged.
Both original fixture and failure log remain in the migration-correction evidence.
Assignment migration tests passed 6/6, including two unresolved/mixed scenarios,
reopen/readback and exact-identity conflict rollback. Formatting, locked all-target
workspace Clippy -D warnings and diff checks passed. Current revision-scoped
independence and clean-home default-role service acceptance are separate open
items; these results do not establish them.


## Issue #128 / Release #120: count running start-phase attempts toward WIP

A real-store regression demonstrated two simultaneous Running clarify attempts for
one nonexempt actor on defined issues in the active release. Start-stage queued
assignments were excluded from active_holder, and Start did not inspect running
attempts. The Start transaction now also checks other issues' running attempts in
pinned open WIP phases, retaining release filtering and role/phase exemptions.
Queued assignments remain allowed; completion frees the attempt for another issue.

The initial fixture roster error is preserved separately from the actual runtime
RED (second Start incorrectly returned Ok). The corrected regression asserts
second-Start refusal, unchanged issue/playbook/handoff rows, and successful Start
after the first attempt completes. Delivery-store tests passed 12/12, WIP unit
tests 18/18 and store WIP 7/7; real-service assignment flow passed 1/1. Formatting,
locked all-target workspace Clippy -D warnings and diff checks passed. Evidence
and pre-edit impact summary: .wingbox/128-verification/start-wip/.
This does not resolve the separate revision-scoped provenance or clean-home role
provisioning acceptance items. The prepared clean-home service test is not included.


## Issue #128 / Release #120: count assigned start phases and validate creation

The refined default contract treats assigned clarify work as active before a
playbook Start. An actual regression failed because active_holder excluded every
start state; a second real-store regression showed creation never called wip_ok.
The existing pure active-holder predicate now respects open/nonfinal/wip flags
without a blanket start exclusion. Assigned issue creation calls the same
transactional WIP guard used by edits, with existing per-issue pinned snapshots.
Unassigned work, future-release queues and explicit wip:false queues remain exempt.

Old tests that intentionally model queued assignments now configure wip:false
explicitly. Their original source/failures are retained, and default start-state
assertions are strengthened. The real-store regression rejects duplicate active
creation/edit atomically, retains an unassigned queue, and starts the next issue
after completion and handback. This supersedes the earlier fixture that allowed
two active assigned start states before testing duplicate Start.

Verification: 119 affected issue tests; issues 7, workflow 7 and working_on 1
service tests; spawn 38 tests passed. An initial spawn_tests:: filter selected zero
checks and is not counted; the actual binary's spawn:: tests then passed 38/38.
Formatting, locked all-target workspace Clippy -D warnings and diff checks passed.
Evidence: .wingbox/128-verification/assigned-start/. The uncommitted clean-home
workflow test remains unrun pending #130 and was explicitly excluded. Revision-
scoped provenance and independent whole-candidate acceptance remain open.

## Issue #128 / Release #120: preserve HTTP replay envelopes

Strict command decoding also rejected the supported client_id send metadata
before the HTTP replay owner could read it. A real private-home admin request
against the frozen 55bb618+role candidate returned HTTP 400 unknown client_id;
replay-metadata/before.log retains that failure. The shared replay owner now
separates only user_send/channel_send client_id from the command clone. Admin,
TLS phone and encrypted plain-phone handlers retain the unchanged original body
for replay identity/digest. Other unknown command fields still refuse, including
legacy assignment keys and internal attachment paths. No public field, request
variant or replay persistence contract changes.

Verification: actual admin replay regression passed (same receipt, one native
message, changed body 409, internal paths 400); 77 phone unit tests, 11 admin
unit tests and all 14 admin messaging service tests passed. Format passed.
Workspace all-target Clippy result is recorded in the immutable handoff manifest.
Phone-browser/TLS end-to-end replay was not exercised by the admin test. Wingbox
queries were stale and exact source confirmed the three entrypoint calls;
coverage.md records dependents and limitations. Authorship P1 remains separate.

## Issue #128 / Release #120: scope independent review to current authorship

Replaced the all-time assignment/legacy-owner veto with internal append-only
current-attempt evidence. Authenticated developer completion records exact native
identity; review and QA preserve the attempt, while a new developer attempt,
revision or adopted configuration invalidates current proof without deleting
history. Unknown legacy authorship remains readable and only refuses a new
independence-dependent action. Assignment alone is not authorship. Ordinary move,
playbook Start and dispatch share the predicate. Schema 7 uses the existing
transaction/migration owner and pre-upgrade recovery copy; no public setter or
invented source revision was added.

Fail-first phase tests exposed both missing positive proof and permanent legacy
veto. The initial wider run exposed obsolete fixtures; their correction supplies
scoped developer proof while retaining self-review, role, result and evidence
assertions. Service fixtures retain declared developer phases instead of erasing
all phase roles before testing review. Original failures are retained under
.wingbox/128-verification/authorship. A separate attempt-ID regression prevents
mixing issue-history positions with evidence-log IDs.

Verification: 123 affected issue tests passed; the final phase run passed 8,
including one additional regression (124 distinct issue tests covered overall).
Actual issue and workflow service suites passed 7 each. The independent clean-home
role-component test was excluded and is not proof for this revision. Final
requirements, formatter and Clippy outcomes are recorded in the handoff manifest.
The 26 requirement tests passed. Initial Clippy refused three collapsible
match/if forms; match guards preserve the same predicates without lint ignores.
Wingbox was stale; exact source confirmed the shared predicate callers. The
coverage report records the pre-edit analysis misses and post-edit query limits.

Final terminal checks: affected issues 124/124, requirements 26/26, issue service
7/7 and workflow service 7/7; formatter and workspace all-target Clippy exit 0.
The final issue run follows the mechanical match-guard lint correction. Service
and requirement runs preceded that equivalent syntax-only correction. No CI,
independent-review or release acceptance is inferred from these local results.

## Issue #128 / Release #120: retain direct second-Start WIP regression

Reviewer11 identified that the assigned-start correction had replaced the direct
second-Start assertion with earlier assignment/create refusal. Added a separate
regression without changing those checks or production code. Two assignments
start in an explicit non-WIP queue; supported per-issue configuration adoption
lets the first start before the second adopts the WIP snapshot. The second Start
must then refuse with the existing holding error, leaving its issue, playbook,
outbox and the first running attempt unchanged. Coordinator and custom non-WIP
cases still succeed. No raw database fixture mutation is used.

The first command compiled but its unqualified --exact filter ran zero tests;
this is not a PASS claim. Corrected selection executed the test and passed all
three scenarios. The affected delivery-store suite and final Clippy outcomes are
retained in start-wip/additive-* logs. Wingbox impact preceded this test edit;
the graph was stale, so exact source and historical26b diff were inspected.
Final outcomes: focused test 1/1, affected delivery-store suite 13/13, formatter,
diff check and workspace all-target Clippy passed. Independent acceptance and
current CI remain separate from this test-only correction.

## Issue #128 / Release #120: exercise QA in the clean-home component test

Reviewer11 found that fixture761a assigned QA without sending a QA action.
The superseding fixturea369 performs actual QA NOT_PASS to fix, checks the exact
actor/result/state history, then repeats developer/reviewer handoffs before PM
publication. A wrong-role QA move during clarification must refuse and leave
the entire issue unchanged. Production roles and privacy checks are unchanged.

Exact private55bb+role0e731 combined source passed the expanded service test1/1,
formatter and focused workflow Clippy. Immutable full/incremental patches and
qa-manifest.json live in .wingbox/128-verification/clean-home-combined; prior761a
snapshot/results remain. This is component evidence, not current PR48 or release
acceptance. Fixture remains separate until the role component is integrated.

## Issue #128 / Release #120: verify ChannelSend HTTP replay

Root accepted narrow supported client_id separation in the existing replay
owner while strict Request decoding remains. Added real private-admin ChannelSend
coverage alongside UserSend: HTTP success, identical response on replay, changed
body 409, forged internal attached field 400, and exactly one native notice.
Both focused service tests passed; formatting/diff checks passed. Production
source did not change. Final focused Clippy status is in the channel handoff
manifest; competing #132/integration builds are coordinated by actual terminals.

## Issue #128 / Release #120: preserve passed contributors across partial retry

Reviewer1 found that Retry invalidated all issue authorship while the delivery
reducer resets only its failed or blocked target. A real-store two-developer
regression failed before the fix: after A passed and B failed, retrying B erased
A's retained contribution. Removed that whole-issue invalidation; successful
Complete still adds contributors and SetRevision/Adopt still require new proof.

The regression now checks both authors remain excluded after B passes and after
restart, and Adopt preserves audit while requiring fresh proof. A separate pure
phase test proves an administrator's developer-phase exit does not infer the
assignee's authorship. The affected issues suite passed 127 tests. Original RED
and final logs are preserved under .wingbox/128-verification/authorship.
Wingbox impact preceded edits; its graph was stale and authorship absent, so
exact source was used. Post-edit diff_functions/usages was also stale/no-match;
real-store assertions establish update_playbook reach, not a graph coverage claim.
Final formatter, diff check and workspace all-target Clippy passed (46.92s).
ChannelSend service regression also passed 2/2 with UserSend; no independent
review or final CI acceptance is inferred.
