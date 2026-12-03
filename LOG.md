# Working log

The component entries below retain their original evidence and historical release labels.
Current release coordination uses #120 (0.8.0); this private preview is not release acceptance.

## Issue: #124 - Release: #120 - authorized-work prompts

Remove maintenance and procedural confirmation prerequisites from the
built-in root prompt, shared first-prompt instructions and project agent
instructions. Reuse available sessions and coordinate actual heavy-job
starts/results without CPU/memory/disk preflights or PM permission rounds.
Keep root/identity binding, peer authority, routing, delivery integrity and
native user-selected Run arguments unchanged. This removes avoidable work
stalls from the current release workflow.

Tests were prepared before production changes under REQ-026/REQ-028;
only superseded prompt-policy expectations change. Exact baseline/final
terminal results and per-dependent limits accompany the immutable handoff.
Fourteen canonical external role files were selectively updated with
hash-bound evidence and native filesystem approval, preserving unrelated
text. Prior sessions' already-received context was not rewritten.
No promptbox/prompbx executable or repository command prefix was found.

Application evidence: the canonical project AGENTS file was reconciled with
#119's exact execution/blocker text and this issue's maintenance default;
its CLAUDE symlink is preserved. Fourteen matching installed role templates
were selectively updated with native filesystem approval, before-hash
checks and atomic writes; after-hashes and original modes verified.
Root separately applied eight global instruction clauses at
/Users/alexeus/.claude/CLAUDE.md (Codex AGENTS symlink preserved); worker
verified the supplied manifest and after-hash76f304f3 without editing it.
All owner evidence is retained with the issue's hash-named handoff.

The exact pure-prompt regression harness fails on original source and passes
on the changed source. This is isolated-function evidence, not a full crate
or native-session verdict. Full affected Cargo tests and Clippy were initially deferred while the
release-candidate heavy build had priority; terminal results follow below.

Review follow-up: replace the old broadcast instruction in both built-in
and installed root prompts with direct next-agent handoff. Extend the real
assembled-prompt test and verify the external root snapshot separately;
preserve all unrelated custom text. Earlier prompt-only harness evidence
is attributed to its recorded source hash, not substituted for final checks.

Release-priority follow-up: keep current-release priority and serial publishing,
while explicitly allowing independent authorized work. The canonical root
release-order snapshot fails the focused REQ-028 check before correction
and passes afterward; direct routing and unrelated-text preservation also
pass. All fourteen current role-file hashes and original modes verified.
The token-only launch_argv source was inspected; no maintenance command
prefix exists there, and no native argv was changed.

Final automated verification on frozen tree3e3ec0be: affected spawn53,
roles10, role_files6 and MCP5 unit tests pass (74 total); cargo fmt --check,
git diff --check and cargo clippy --workspace --locked -j1 -- -D warnings
all exit0. Checks ran sequentially with CARGO_BUILD_JOBS=1 and a private
per-tree target. The own single-thread graph emitted its final index;
AUTO_REFRESH=0 queries confirm first_prompt/ROOT_PROMPT reach the actual
new regression and role/preset/file consumers. Full graph build exit was
not retained by its detached launcher; successful index/query evidence is
reported with that limit. Original pre-edit cross-ref impact evidence and
post-edit own-graph supplement are distinguished.

Root's supported roles response independently matches canonical root
prompt SHA d41699fd (HTTP200); this proves the current read response, not
retroactive session context or native approval behavior. Independent
global-rule review found no additional issue. Native/browser/installed
binary acceptance and release publication remain outside this change.
The final LOG-only evidence update leaves every Rust byte identical to
the checked tree; no heavy checks are rerun for this documentation edit.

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

## 2026-11-30 - Private integration preview

Combined exact #124 input tree 7cd686ca with #128 head c45cfcb and applied
the accepted #130 role-provisioning slice 0e731f93 in a private Git index.
Resolved only additive AGENTS/changelog/requirement entries and retained both
component logs. REQ-057, REQ-059 and REQ-060 each remain on one physical line.
No build or runtime checks were run for this combined tree. #119 origin and
#128 production findings, #115 scope/evidence, #129 UI, remaining #130 work
and final native/release checks remain open. Shared source/index unchanged.

### Private preview root-prompt component

Applied exact #130 root-prompt delta 4f79f23a over its verified role parent.
Both before/after file SHA256 values match the immutable component manifest.
Author reports targeted test red-to-green, formatting and Clippy passing;
independent source review accepts only the supplied two-file delta. No tests
were run for this combined preview; active custom role files are unchanged.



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

Private integration preview: preserve role notice plus machine-origin exact handoff assertion. No combined test/runtime/release acceptance.

Private integration test correction: bind native frame and machine identity to exact handoff receipt; preserve role notice and no-resend checks. Source/static formatting only; runtime verification pending.


## Issue: #130 - Release: #120 - teamwork workflow support

Add a user-directed workflow configuration skill, user-run canonical admin
helper, and offer-once pipeline role presets. Preserve custom roles, selected
workflow overrides, native permissions and message delivery boundaries.
Verification is recorded in the associated component handoffs; final integrated
service, installation and release verification remain pending.

Private package composition: preserve reviewed helper-v4 bytes and both document inputs. Integrated runtime and final release verification remain pending.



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

Private accepted core-corrections composition through74db: migration, assigned/Start WIP and replay fixes merged. Authorship and validation gaps remain; combined runtime not verified.

Private integration correction: first source-bound d29 build failed E0063 because virtual Bridge lacked #82 client_pid. Set explicit None and extend REQ-059 machine-origin test to assert no native process/client/socket/restart. Original build101 retained; affected cached verification pending.

Private integration fixture correction: e2 merged workflow run failed before delivery assertions because save_role(project-manager) duplicated newly provisioned defaults. Shared delivery_project now uses the real preset roles; manager assignment and all delivery/security assertions stay. Original 0/1 failure retained; six helper callers require affected workflow suite verification.

Private integration origin-assertion correction: workflow suite reached scenarios,5passed/2failed. Two legacy assertions still treated generated handoffs as user-origin; now require typed Bridge origin and count complete outbox plus exact single machine receipt, retaining target/restart/no-broadcast controls. User initiator metadata assertions stay. Production code unchanged; two affected reruns and Clippy pending.

Private partial integration verification terminal: source f6ef853 with production Rust equal e2f203; immutable binary SHA256 5880dc6d34eebb83638810364a6a8f4b46660419577782e5e36e8cce9933f06f. Build/fmt/all-target Clippy exited0; machine-origin exact unit1passed, five unchanged workflow cases passed on a474, and both corrected handoff/recovery cases passed exactly once on f6ef. Original E0063/duplicate-preset/old-user-origin failures retained. Separate UI composition bd7b530 has44 affected Bun tests passing. All10632 pinned source files reverified after commands. This is partial QA input, not final0.8: current core authorship fixes,119projection,132selected tests,129 binary and115policy inputs remain to compose/verify. No shared service install, release publication or native model approval claim.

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


Issue #129 / Release #120: add current-assignee and release filters to the
issue board and list, using exact session identities and project-scoped release
catalogs. The 44 affected unit tests passed. Headless CDP issues.pipeline passed
against binary SHA256 75f359237d05c2ffa518b1c17d75167dcab315bafaf3cdc81d2059a3f9340c10,
including release/assignee filters, stale CAS, phase move, future-release WIP,
focus and project-switch checks.
The affected Rust host passed cargo clippy --workspace --locked -j 1 -- -D
warnings and cargo fmt --all -- --check. Final core integration and review
remain pending.
The workflow example tests now expect the REQ-060 assigned field in place of
the retired phase-specific fields; the former expectations are preserved in
the base commit. The live move selector uses stable session IDs.

Private UI-component composition preserves reviewed655c production/test bytes. Final corrected-core integration, source-bound browser checks and release remain pending. Running partiald29 build unchanged.

## Release 0.8 integration: compose accepted core and validation inputs

Composed current core 7d9, additive Start recovery, selected QA fixture and
reviewed UI into the private integration tree. Retained the Bridge client identity
and preset/origin fixture corrections. This composition has not been built or
executed; final 119 projection, 115 policy, native QA and CI remain pending.

Issue #119 / Release #120: project the internal bridge session's public project
as the existing project name while retaining its canonical path and stable ID.
The real-service channel regression failed first with a false cross-project
path label. A persisted old record reproduced the same error after restart;
the read boundary now projects local bridge records in memory without a data
migration. The focused real-service workflow regression, channel integration,
five transport rendering tests and uncertain-delivery control passed. Locked
workspace Clippy, formatter and diff checks passed; release integration remains.

Release integration: merged the 119 projection test with existing receipt-bound
frame/status assertions; the new restart identity assertion also selects that
receipt. No final-tree execution or independent composition acceptance yet.

Release integration: actual eight-workflow run passed seven and failed the new
read_channel projection assertion because default role provisioning adds a second
channel entry. Retained the original failure. The test now obtains the machine
identity from the exact handoff receipt, keeps the full two-entry count and checks
exactly one machine line with its exact target/project and no other-project before
and after restart. Other-project empty and existing native/forgery checks remain.
Production source is unchanged; corrected execution and review are pending.

Release integration CDP: the first actual headless issues.pipeline replay failed
during setup because save_role tried to recreate the provisioned project-manager
role. Removed only the three duplicate role creations for PM/clarify/developer;
all real role assignments and pipeline/CAS/filter/focus assertions remain. The
failed report is retained. Production source/binary is unchanged; replay pending.

Release integration verification: exact composed production tree7ba8 built and
passed132 affected issue tests. The eight-workflow run passed7 and exposed the
role-plus-handoff projection assertion mismatch; its test-only correction1fc6
then passed the exact test, full formatter and all-target workspace Clippy. This
is not one8/8 run on1fc6. The headless CDP pipeline initially failed duplicate
default role creation; test-only correction1a5c then passed1/1 on immutable binary
97c86900881981ed38fbf9a06fa09bb6b66762ab82623de0150ced258ca0455e.
Main and pinned vendor file hashes were verified before/after each run. Original
failures remain. #115, native acceptance, final independent review/version/CI and
publication/update checks are still required; this is not release acceptance.

Issue #119 / Release #120: refuse the virtual bridge notification identity at
the existing public session-list and channel-read caller boundaries. Separate
real-service tests first reproduced acceptance of its observed ID in each path;
the corrected workflow and channel scenarios passed. Anonymous and native
listing and persisted machine history remain covered. Release integration and
independent review remain separate.

Release integration: composed the 119 public-caller guard delta with the
receipt-derived machine identity and existing two-line projection controls.
No source checkout or cached target changed during QA2 handoff. New production
guards and the merged test remain pending independent review and execution.

Issue #134 / Release #120: spawn fixtures now edit the offered QA role using
its current version instead of attempting to create it again. The custom test
prompt and root-protection assertions remain; the original duplicate-role
failure is retained in .scratch/qa95/spawn-nobody.log. Affected spawn tests
are pending execution on the composed candidate.

Release integration: applied the reviewed 134 test-only QA-role CAS fixture
correction to the guarded b780 candidate. Production is unchanged from the
6ff79184 binary; full workflow8/8, channel1PASS/1ignored and CDPpipeline1/1
passed on b780. Corrected spawn execution and final all-target Clippy pending.

Release integration verification: guarded production tree b780 built with
formatter success and passed all8 workflow tests, channel1PASS/1ignored and
headless CDP issues.pipeline1/1 with no console errors. The test-only134
fixture composition32d3 passed six affected exact spawn integration cases
independently under QA2, formatter and final workspace all-target Clippy.
Main and pinned vendor file hashes were reverified; no production rebuild was
needed for the fixture-only changes. Original setup failures remain preserved.

Prepared a draft integration PR against current main593056e for CI validation,
not a versioned or published release. The source remains0.7.0 until final
versioning. #115 policy scope/input, authenticated native acceptance, broader
119 review and final exact-SHA CI remain open. No tag, release publication,
shared installation or shared daemon restart was performed.

Issue #130 / Release #120 (0.8.0): corrected two admin role fixtures on exact
PR49 base dad56e886db30367018d431069b168b2bbaf3d17. REQ-060 provisioning
adds clarify, developer, project-manager and qa once, so the legacy role-list
expectations and the auditor-to-qa rename contradicted the production source.
Keep the pipeline roles, use a custom rename destination and assert that a
rename onto qa is refused without changing role files or assignments. Preserve
the existing migration, external-edit, version-conflict, rename-delivery,
deletion and admin-only assertions. Production behavior is unchanged.

Before editing, the isolated native baseline reproduced both CI failures
(1 passed, 2 failed); the sandbox attempt failed earlier on socket permission.
After correction, admin_messaging passed 15/15; after formatting, roles_ passed
3/3 and routing scoping passed 5/5. Initial fmt required wrapping one call;
final cargo fmt --check and workspace all-target Clippy (-D warnings) passed.
Wingbox impact preceded edits; its routing edges over-resolved the receive
helper, which routing actually defines locally. The named routing tests were
still run. LOG.md is not source and has no graph dependents. No changelog entry
is needed for this test-only change. Independent review, exact final-candidate
CI and broader release acceptance remain separate.

Issue #140 / Release #120 (0.8.0): the Codex app-server integration fixture
assumed `qa` did not exist. On pinned base 92adb458, `role_files::load`
already offers `qa` via `RoleBook::with_presets`. The standalone baseline
stopped all three tests at setup with "A role named qa already exists".
Read the preset's current version and edit its prompt through the admin
page. This preserves the fixture's prompt and all downstream assertions
about thread creation, identity, role, and close behavior.

Standalone verification on 92adb458: `cargo test --test codex_remote --
--test-threads=1` returned 0 passed, 3 failed before the edit and 3 passed,
0 failed after. The bridge executable hash stayed identical across both
runs. `cargo fmt --check`, `git diff --check`, and workspace all-target
Clippy with `-D warnings` passed. Wingbox reports that the three executed
tests call the only changed function, the fixture's `bridge` helper.
Baseline and passing logs are preserved separately for review.

Issue: #137 / Release: #120. The Issues List now reserves readable Title width and
scrolls its other columns inside the list. The open issue pane scales with the
window so the list controls remain usable at narrower widths. A pinned PR49
headless CDP check first reproduced the narrow Title (169px, no horizontal
overflow), then passed after the CSS change. The registered headless QA action
`issues-layout.table` passed at 1440px, 1100px and 900px with detail open and
closed; it verifies restored table width, keyboard scrolling, search and row
navigation. Release integration and independent review remain separate.

Issue: #137 / Release: #120. The layout QA action now restores the shared
headless browser viewport in `finally`. Its added assertion failed first at
900x900; the paired `issues-layout.table workflow.graph` run then passed 2/2,
and the following workflow screenshot returned to the harness's 1440x900.

Issue #132 / Release #120 (0.8.0), 2026-12-01: corrected the isolated
browser QA issues/workflow fixtures for the release-linked/single-assignee
contract. PM assignment, default phase roles and real session completion
replace obsolete owner/reviewer/qa_owner requests; presentation checks retain
search, sorting, markup safety, focus, history, missing-folder, session-state,
exact-ID chat and cross-project assertions. Three session states use separate
assigned cards. The current list has seven columns, including Assigned and
Release. No production contract or guard changed.

Source-backed judging-check correction: the single Assigned rule disables
adding another rule through the UI. A malformed draft still proves per-rule
error placement, canonical validation and rejected-save/no-mutation behavior.
Default phase completion without a selected successor now queues unassigned
QA work; the checks additionally refuse an explicit wrong-role assignment
without any issue/history mutation, then verify atomic QA assignment-plus-move
on another completed issue. These expectations follow src/admin/workflow.js,
src/admin/admin.js and src/issues/phase_tests.rs rather than restoring old wire
fields. Original CI and local failures are retained.

Verification on exact PR49 dad56e886db30367018d431069b168b2bbaf3d17:
headless CDP `bun qa/run.ts issues workflow` reproduced 4 PASS / 9 FAIL, then
passed all 13 affected cases with 0 FAIL / 0 SKIP after the fixture correction.
The immutable 6ff79184deff780358bcc54eb433c8e8ef743e960db384a23417246fa1de8c90
candidate was reused: 240 production src/Cargo/build inputs match its manifest;
all 398 non-vendor manifest entries were compared. Before/after QA and binary
hashes match for the final run. `cargo fmt --all -- --check` and
`git diff --check` pass. Standalone strict tsc was attempted but cannot pass
without the repository's missing Bun/Node ambient definitions; no dependencies
were added. Fresh single-job Wingbox build and pre-edit impact cover both QA
files through qa/domains/index.ts and qa/run.ts; actual runner execution covers
both dependents and each fixture helper. LOG.md is not source in the graph.
Evidence: isolated .scratch/issue-132-ui-ca307/.wingbox/issue-132-evidence.
Clippy is deferred while actual peer cargo/rustc jobs run; it is not a PASS.
Independent review, final integration CI, native acceptance and release
publication remain outside this fixture-only result.

Issue #132 / Release #120 (0.8.0), review correction, 2026-12-01: removed
the obsolete QA_A1_STUB page override from workflow.rules. The override
indexed live sessions by display names while the current fixture uses stable
session IDs, stripped rules before sending saves to the real bridge, and
fabricated assignment responses. The scenario now exercises the current
backend with or without the legacy environment flag and checks the chosen
QA assignee plus persisted move history. The wrong-role refusal, duplicate
rule rejected save with unchanged workflow, unassigned queue transition,
and browser editor assertions remain. Review1's flagged failure and the
original nine QA failures remain in their separate evidence logs. Affected
headless CDP and check results are in the immutable revision evidence under
.scratch/issue-132-ui-ca307/.wingbox/issue-132-evidence.

Issue #132 / Release #120 (0.8.0), probe review correction, 2026-12-01:
required release metadata missing from workflow.rules now fails its QA
assertion instead of reporting Skip. Removed the obsolete skip import and
comment. A focused regression calls the real probe with boundary replies:
before the correction it received Skip instead of QaError (1 PASS/1 FAIL);
afterward both missing-metadata and valid-metadata checks pass. The probe
exports its narrow pageOk/expect context for this regression. No browser,
assignment, refusal or successor assertions were removed.
Headless real-backend CDP on the unchanged immutable 6ff79184 binary passed
all five workflow cases, then QA_A1_STUB=1 workflow.rules passed 1/1; both
runs had 0 FAIL/0 SKIP and identical before/after source/binary hashes.
`bun test qa/domains/workflow.test.ts`, `cargo fmt --all -- --check` and
`git diff --check` passed. Pre-edit Wingbox impact named index.ts and run.ts;
the new test file initially had no graph entry, then usages confirmed its
two calls to a1Probe. LOG is non-source. Prior Rust Clippy evidence and the
missing Bun/Node typings limitation remain as recorded; no new local Clippy
or strict tsc PASS is claimed. Original failure/review packets are preserved.

Issue #143 / Release #120: correct the Codex restart fixture to edit the
provisioned qa role with its current file version, retaining the hold role,
prompts and full restart/client/pending-delivery assertions. The pinned
9886e77 baseline failed at duplicate-qa setup. The author sandbox run stopped
on Unix socket permission before assertions; root independently replayed the
unchanged compiled test and passed 1/1 in 17.53s. Independent reviewer replay
passed 1/1 in 17.56s and verified all 240 production inputs, exact fixture
source, executable and unchanged assertion-block hashes. Wingbox impact
reported no external test dependents; fmt and diff checks passed. Native
permissions were unchanged. Final composed-binary QA/CI remain separate.

Issue #115 / Release #120 (0.8.0): bridge-managed Codex launches default to
`--ask-for-approval never` and `--search`. The existing Run approval field
gains `never`, with the configured Codex sandbox. Explicit saved approval
choices and launch flag overrides continue to apply on authorized admin
starts and restarts. Agent and senderless starts use the bridge defaults.
Search defaults yield to explicit search choices. The existing REQ-041
thread/start payload and Codex client resume path carry the same fields.

On the pinned base the new launch unit tests failed before implementation.
On the composition with independently reviewed #140 (9eb275b), launch
units passed 55/55, the existing REQ-041 wire unit passed, and spawn and
codex_remote passed 7/7 and 3/3. The headless Chrome Run tab check passed
default display and explicit override save/readback after reload with no
console errors. Formatter, diff, JavaScript syntax, and workspace
all-target Clippy with -D warnings passed. A separate Codex wake restart
diagnostic stopped before target assertions at its unchanged duplicate-qa
setup. The PM has the preserved failure log for separate tracking.

Installed Codex 0.172.0 CLI help and native schema generation passed.
Authenticated native endpoint, effective approval and search settings, and
delivery receipts remain pending after the isolated auth attempt expired.
Evidence and pinned native source references are in the #115 handoff.

Issue #115 / Release #120 (0.8.0) review correction: apply the Never
approval default only to authorized admin Run starts and restarts. Agent
and senderless command-line launches retain native approval behavior even
when an admin has saved an explicit choice. Live search is independent of
origin, and explicit admin Run settings still apply. The Codex sandbox
selection and REQ-041 thread/start payload are unchanged.

The failing-first origin test on 9886e77 observed `--ask-for-approval
never` on a non-admin launch with saved Ask. After the correction, launch
units passed 56/56, the REQ-041 wire unit passed, and the isolated spawn
and codex_remote suites passed 7/7 and 3/3. The remote test captured a
root-agent child without an approval override. Formatting, diff checks,
and all-target Clippy passed. Authenticated native acceptance and release
candidate CI remain pending. The separate duplicate-qa wake fixture is
tracked in #143.

Issue #35 / Release #120: prepare the 0.8.0 package and dated changelog for
source-bound candidate verification. The local tree composes reviewed role
and QA fixture fixes, the Issues layout correction, and the c6e4263c Codex
user-default implementation whose independent review is still pending.
Unstarted issue #139 is queued for 0.9.0 under the user small-release rule.
No publication, installation, final QA or CI success is claimed here.

Issue #115 / Release #120 (0.8.0): integrate importer correction c08c5517
onto the composed candidate. Preserve explicit on-request aliases in the
Run choice, including all installed-CLI short/long/attached spellings.
Runtime and test blobs exactly match author manifest77462f6098ea; root
impact was run before edits. Author RED, 58 spawn tests, REQ-041 wire,
headless alias/default CDP and all-target Clippy passed. Independent delta
review and final composed candidate verification remain pending.

Issue #144 / Release #120 (0.8.0): update provisioned project-manager and
developer test-role prompts with their current file versions in Issues and
working-on fixtures. Preserve all behavior assertions and original RED
(7 + 1 duplicate-role failures). Root independently replayed the exact
frozen patch085b68db: Issues7/7 and working_on1/1 PASS, source/test/bridge
hashes unchanged; author all-target Clippy passed. All 240 production/build
inputs equal candidate b9f4500, so final binary85bc9aaa remains applicable.
Independent source review and corrected exact-head CI remain pending.

## 2026-12-01 - Terminal tabs for managed starts (Issue #147, Release #146 / 0.8.1)

- User clarified the hotfix: reuse an existing terminal window with a new tab;
  create a window only when none is open. iTerm already follows this policy.
- Terminal now uses its standard New Tab shortcut, waits until it is frontmost,
  identifies exactly one new TTY before sending the launch command, and restores
  the previous application on success and failure. Shell readiness, quoting,
  title, role/model choice, native approval settings and root protections stay
  on their existing paths. Terminal tab creation needs OS Accessibility access;
  a refused or ambiguous creation fails before typing into an existing tab.
- Use the dedicated macos-15-intel pool for Intel release builds. The 0.8.0
  release's Intel job twice failed runner acquisition on the ARM pool; the
  dedicated Intel recovery succeeded. All three 0.8.1 binaries will be rebuilt.
- Failing-first Terminal-tab regression: 0 passed / 1 failed on d040's old
  window-only command. Candidate checks: 59 spawn/restart unit tests, 7 spawn
  integrations and 3 remote Codex integrations passed; fmt, diff checks,
  all-target workspace Clippy with -D warnings and the local build passed.
  The generated AppleScript compiled with osacompile (compile only).
- Wingbox impact was captured before edits. The changed production function is
  terminal_command, reached by spawn/service::run_planned and direct tests in
  spawn_tests; the file-level graph lists 26 direct / 91 total dependents.
  Markdown, manifests and release YAML are non-source in the graph. Deeper
  unrelated file-level dependents were not separately replayed.
- Actual Terminal UI verification is still open: Computer Use explicitly
  refused access to com.apple.Terminal. No substitute UI route was used after
  that refusal. Independent review and hosted CI are also pending; this log
  records a candidate, not publication or a release-wide PASS.

## 2026-12-02 - Correct Terminal targeting and verify native Codex (Issue #147, Release #146 / 0.8.1)

- Independent source review found global first-new-TTY selection could target
  another start, and restoring the app did not restore its selected tab.
  The correction binds the target to a captured window and new TTY, verifies
  the expected tab count, restores the prior selection, and serializes Terminal
  starts in the process. iTerm retains its native tab creation path.
- Three regression checks failed before the correction; the affected spawn
  suite then passed 61/61. Root formatter, diff check, all-target workspace
  Clippy with -D warnings and AppleScript syntax compilation passed. The
  syntax check is not execution of Apple Terminal.
- An actual candidate Codex client opened in a new iTerm tab with ChatGPT
  remaining frontmost, and the previous iTerm selection unchanged. It called
  the existing bridge MCP list_sessions and send_message tools with its exact
  native UUID and a delivered correlated private reply. A managed restart
  retained that UUID, changed PID 86243 to 91094, and delivered another MCP
  reply while Telegram stayed frontmost and the old iTerm selection remained.
  This runtime evidence binds to original candidate binary 128ecfb1 and the
  unchanged iTerm path; the final corrected source must be bound separately.
- Native report: .scratch/hotfix-081-evidence/focus-qa/native-focus-qa.
  43714b1fee10786f802a2ccee21e220700487dbc2dac9f54930fa1abdc43da8b.json.
  The owned QA client and private daemon were closed normally; the shared
  native app server and existing sessions survived.
- Actual Apple Terminal UI remains unverified because Computer Use denied
  access. The corrected script fails on ambiguous tab counts; outside activity
  in the same window cannot be attributed through Command-T's return value.
  Root owns final source review, exact-candidate CI, publication and update
  verification; none is implied by these component results.

- Coordinator shipping decision after correction review b9e55707: retain the
  reviewer's residual same-window manual-interference finding, without
  relabeling it an independent ACCEPT. Captured-window targeting, per-process
  serialization and prior-tab restoration fix the observed bridge cases.
  The remaining scenario requires the shortcut to fail while the user creates
  a new tab in that same window during the five-second wait. Document this
  interaction limit; iTerm's direct object-returning creation is the verified
  default on this host. User explicitly directed publication. This decision
  does not claim Apple Terminal UI QA or concurrent manual-input attribution.

## 2026-12-02 - Issue #169: agterm terminal prototype

- Added agterm as a macOS Run choice and the preference for new settings when
  a compatible installed executable exists. Explicit saved choices remain.
- The adapter uses agterm 0.45.0's local control API, pins a local window and
  sends the existing bridge launch-token command with noSelect. Bridge identity,
  role assignment, native arguments and approval selection retain their owners.
- Lost create replies retain the pending claim/role and surface uncertainty;
  they do not retry creation or fall back to another terminal.
- Preserved the unsupported-choice RED and the first component GREEN (64/64).
  Intel app build, real agterm/Codex verification, final checks and release
  are still pending. No new default has been installed from this prototype.

- Candidate 0.8.2: old-bundle and stale-socket regressions reproduced 2 FAIL
  before correction; native bundle version/architecture selection and read-only
  version probing now pass 69/69 spawn component checks. The architecture
  check uses lipo input-first; a positive compatible-bundle test caught the
  original incorrect argument order. Test fixtures use the native test binary
  because system tools carry arm64e rather than generic arm64 on Apple Silicon.
- Affected spawn/Codex remote integrations passed 7/7 + 3/3 on the first
  prototype. Corrected source built and all-target Clippy passed; final
  candidate integration/CI and actual agterm runtime remain pending. A real
  headless CDP Run-form check passed 3/3, including persisted agterm selection,
  approval settings and flag validation, without touching installed settings.
- The first hosted Intel app build was canceled before an invalid lipo guard
  could reject its output. The corrected recipe retains the upstream v0.45.0
  tag so build metadata is 0.45.0, checks native executable architecture and
  signatures, stages a reusable library cache, and retains build diagnostics.
  Its result is still pending. No agterm installation/default or 0.8.2 release
  is claimed by this candidate preparation.

- Exact 0.8.2 source 98dc165 passed 69 component checks, spawn 7/7,
  Codex remote 3/3, a native binary build and all-target Clippy. Independent
  source review accepted the corrected installation selection and stale-socket
  handling. Actual Agterm/Codex execution remains pending the Intel app build.
- Matched the hosted library cache restore/save keys and paths so a later
  prototype attempt reuses the already staged libraries. This workflow-only
  correction does not change the currently running pinned app build.

- Issue: #169; Release: #148. Registered the existing REQ-028 Run terminal
  QA as `run.terminal`, including restoration of the previous terminal setting
  in `finally`. `bun qa/run.ts --list` lists the new action. The first sandbox
  CDP attempt failed because the relative SB_BIN did not resolve from the
  daemon's test home; the absolute-path attempt failed with OS error 1 during
  Codex discovery. The requested outside-sandbox run was canceled before it
  executed. The author did not verify the new action at runtime; final-candidate
  CDP verification remains with the root session.
- Issue: #169; Release: #148. Strengthened `run.terminal` to begin from an
  explicit iTerm choice and check that choice before saving agterm, so the
  persistence assertion cannot pass merely from an existing agterm default.
  The prior terminal choice remains restored in `finally`. Runtime validation
  of this revision is owned by the root session and was not run by the author.

- Issue: #169; Release: #148. Root ran the strengthened permanent Run action
  followed by approvals and flag checks through real headless CDP: 3/3 passed,
  zero failures or skips. The existing user Run configuration was not changed.
- The pinned Intel Agterm source build ran on macOS 15.7.7. Its original
  hosted verification failed only because SwiftPM regenerated Package.resolved
  originHash metadata. All dependency pins, other lock fields and source files
  were unchanged; architecture, version and deep signature checks passed.
  The recipe now permits only that metadata difference and rejects changed
  pins or schema fields. The original failure and exact diff remain retained.
- Actual native Codex Terra launch, list/send MCP replies and normal restart
  passed through the Agterm adapter. Transparent private fault injection lost
  one create reply and one restart reply: both surfaced uncertainty, retained
  role claims and delivered real replies without duplicate session creation.
  The QA UUID stayed fixed across three client PIDs. Foreground app and the
  selected Agterm session stayed unchanged for all four creation calls.
- All owned private clients, proxy, app and bridge were closed; the root,
  shared native app server and installed 0.8.1 bridge survived. Immutable
  native-prototype.c0df5c7f evidence binds 94 artifacts and the 150 actual Cargo
  dependency inputs to the tested binary. A separately opened normal-profile
  Agterm API is ready; first cold app activation can raise the app, as documented.
  Release CI, publication, updater and installed 0.8.2 verification remain open.
- Independent recipe review found that an index-based diff could miss a staged
  source change. Both the archived source diff and verification now compare
  directly with pinned da326f5a; the lock baseline also uses that commit. An
  isolated real Git checkout reproduced the old false acceptance and proved
  that the new guard rejects the same staged tracked-file change. Metadata-only
  acceptance and dependency/schema refusals remain covered and passing.

## 2026-12-02 - Explicit full CI invocation (issue #171)

- Add workflow_dispatch to the existing CI workflow so release verification
  can request the complete suite on an exact ref when PR events expose no run.
  This does not diagnose the missing hosted event or replace its evidence.
- All jobs, steps, triggers already present, and permissions are unchanged.
  Parsed YAML comparison verifies the only workflow difference is the new
  event. Wingbox classifies the unchanged workflow blob as non-source; job
  dependencies were checked directly in YAML. No product code changed.


## 2026-12-02 - Saved worker permissions (issue #171, release #149 / 0.8.3)

- User starts and validated root worker starts now inherit the saved harness
  approval choice. Senderless starts retain native defaults; arbitrary saved
  extra flags remain user-start-only. Existing root identity, role and project
  checks are unchanged.
- Codex 0.173 remote resume ignores permission CLI overrides. The bridge now
  applies explicit choices through native config/read, thread/resume and
  thread/settings/update before the terminal client runs. Native requirements
  and refusals remain authoritative. Workspace roots/network/exclusions and
  reviewer configuration are preserved unless explicitly overridden.
- The native API cannot reset an existing thread to computed configured
  defaults. Incomplete remote restart choices fail before the old client is
  stopped; explicit approval+sandbox choices work. README documents this limit.
- Independent review found a settings-change race between restart preflight
  and claim. A deterministic terminal gate reproduced it (0/1), then pinning
  the validated Run settings through Pending passed the same regression (1/1).
- Earlier failing-first root-approval and native-wire evidence is retained.
  Before the race correction: 73 spawn units, 4 remote integration cases,
  7 spawn integration cases, formatting and workspace Clippy passed. One
  added refusal assertion incorrectly expected an HTTP error; the existing
  admin contract is HTTP 200 with Reply::Error. Its original failure is kept,
  and the corrected assertion checks the refusal and the original live PID.
- Real native candidate 05a68a12 launched Codex Terra in Agterm, completed bridge
  list/send with delivered receipt ecdf840a, then restarted the same thread
  01a23762 from PID 89749 to 90749 and delivered receipt 84fa3ac1. All three
  observed turns used never/danger-full-access. The harness did not change
  that thread's permissions or MCP approval map. Owned clients and private
  daemon were closed; root, shared native server and installed bridge survived.
  This runtime evidence predates the settings-race correction; final source
  checks, release CI and installed-version acceptance are recorded separately.
- Wingbox impact preceded production/test edits; restart/spawning reach the
  daemon entrypoint and discovery/role/launch boundaries. The remote and spawn
  integration suites cover those flows, permissions units cover parsing and
  configuration precedence, and the wire test preserves thread/start. Native
  Codex source was inspected across repositories because those contracts are
  not edges in the bridge graph. Original failures and impact outputs remain
  under .scratch/issue-171-evidence in the hotfix checkout.

## 2026-12-02 - Restart lifecycle fixture correction (issue #171)

- CI 46921911204 on 47093fc passed four jobs but failed one of 21
  codex_wake cases: the lifecycle fixture requested an incomplete native
  permission reset, correctly refused before stopping its old client.
- The fixture now saves an explicit OnRequest/workspace policy and answers
  native config/read with its configuration object. It also checks the exact
  thread/settings/update request. All original client replacement, lost-session,
  pending-message and server-survival assertions remain unchanged.
- The corrected focused case passed 1/1 in 17.69 seconds. The original CI
  failure is preserved in .scratch/issue-171-evidence/ci-failure.log.
  Production and build inputs are unchanged, so the existing native launch
  and restart packet remains applicable; corrected-head CI is still required.
- Wingbox impact preceded edits and found no dependents of tests/codex_wake.rs;
  its analysis links the fixture to the native thread and control boundaries.
  The changed function is itself a Tokio integration test, with no callers in
  the graph. The test executes the daemon through the admin and native sockets.

## 2026-12-02 - Atomic first-request caller lookup (issue #171)

- A parallel codex_remote run failed the existing immediate root request with
  "The calling session is not live on this laptop". The old control path
  discarded its refreshed caller listing and requested another snapshot; a
  watcher event could replace it between requests.
- One event now refreshes an absent caller, requires actual live membership
  outside restart, and returns all local sessions from that same snapshot.
  Existing provider, root, project and shared-process checks retain their
  inputs. Remembered restart overlays remain visible but cannot authorize
  caller operations.
- The deterministic two-request regression failed 0/1 before the correction
  and passed 1/1 after it. It models the event-owner interleave; actual daemon
  coverage includes the unchanged first-root-request case plus unknown and
  failed-restart caller refusals. The initial exact-name filter ran zero tests
  and is retained as a filter miss, not RED evidence.
- Wingbox impact preceded all edits: spawning reaches daemon/restart and
  tests/control; daemon reaches control and routing/scoping plus its admin,
  delivery, native-peer, phone, install, tray and update adapters. Local
  control/routing/spawn/remote/restart checks cover the changed control path;
  broader adapters compile under all-target Clippy and remain in release CI.
  The graph links request_caller_sessions to spawning_tests; it misses the
  new Bridge method, and flow is module-level, so that path was read directly.
  New-test and documentation queries were outside the prior graph.
- Local final-delta checks passed: deterministic race 1/1; remote Codex 4/4
  with default parallel execution; control 8/8; routing 17/17; spawn 7/7;
  focused restart 1/1 including both away-caller refusals. Formatting and
  diff checks passed. Full hosted CI and new-source native proof remain
  release gates; earlier native evidence is historical for this delta.
- All-target workspace Clippy with warnings denied passed in 1m 22s.
  Independent reviewer accepted the source delta with synthetic-owner and
  author-run evidence limits; exact-head CI and native delivery remain open.

## 2026-12-02 - Preserve failing responsive QA evidence (Issue #173)

- Release: #150 (0.8.4). The prior exact-head PR UI failure remains a real
  keyboard-scroll timeout with unknown cause. Its screenshot was captured
  after the layout action restored the viewport, losing the failing 900px
  state. The same-head manual run and one targeted diagnostic passed; neither
  establishes that the original failure was a product or harness defect.
- Capture the first failure image before viewport cleanup and reuse it in the
  runner's report. Log the actual failing viewport, focus and scroll geometry.
  Keep the original assertion, timeout, failure result and cleanup unchanged.
- A real headless CDP regression forces a keyboard failure at the browser edge:
  RED had no retained screenshot; GREEN preserves a 900x900 image and restores
  the original viewport. The real qa/run negative path still exits 1 with the
  keyboard timeout and points to that 900x900 image. This controlled failure
  proves evidence retention, not reproduction of the original CI cause.
- Wingbox impact preceded edits to issues-layout, context and run, using the
  identical released-source graph. Context reaches the QA domains/scenarios,
  browser and runner; the affected QA catalog exercises those consumers.
  The added test imports the real action, context, browser and private bridge.
  Its impact query was after creation (new-file query miss); its graph has no
  dependents. Graph queries later reported one changed file;
  direct source confirmed the changed production-test paths. Demo consumers
  are not driven by this QA correction. No bridge/UI product source changed;
  the private test daemon uses the checksum-verified released Intel binary.
- Evidence: .scratch/issue-173-evidence. Setup failures (non-executable downloaded
  asset and omitted session forwarding in a scratch CDP wrapper) are retained
  separately from the behavioral RED/GREEN. Full affected browser results and
  independent review are pending at this entry.
- Independent source review found no blocking issue in patch 2be1051a;
  independent headless regression passed 1/1 with all seven assertions, including
  first-image reuse (log SHA256 3a26105e071e440f619ace48fea9e7a9d4728c11e1a90431a0a89f01221486b4).
- The affected catalog was interrupted with exit 130 after 45 passes, zero
  failures and zero skips, when the installed bridge reported process-discovery
  timeouts and an automatic project graph refresh spawned 16 workers alongside
  the active Rust build. That refresh tree and this owned catalog were stopped;
  the bridge subsequently responded. Partial checks are not an aggregate PASS;
  remaining cases await the end of the active developer build. No source
  assertion was changed due to the interruption. The unresolved original
  keyboard timeout is retained in #174 / Release #151 (0.8.5).

## 2026-12-02 - Issue #77 / Release #150: readable delivery failures

- Ported the preserved #77 change onto the 0.8.3 release so refused and
  uncertain delivery reasons appear as literal text under the message, while
  retaining badge tooltips and recipient labels for grouped deliveries.
- The REQ-019 headless browser action failed against the published 0.8.3
  x86_64 binary, verified against release SHA256SUMS: the refused reason did
  not appear. The first attempt used the wrong architecture and did not run.
- Wingbox impact preceded edits: admin.js reports no static dependents; CSS is
  not graph source. The chat QA module has nine direct and two transitive
  dependents. Graph findings do not capture dynamic page rendering.
- The rebuilt candidate passed headless CDP: chats.delivery.reasons,
  chats.dm.send, chats.channel.post, chats.edit.delete and attach.view (5/5,
  zero skips). The focused test checks literal text, both states, badge title,
  desktop and phone widths, and removal after delivery. Report:
  .scratch/issue-77-green/sbqa-report-sWZCoB/report.json.
- node --check src/admin/admin.js, cargo fmt --check and git diff --check
  passed. The pre-edit graph names renderThread and chats as changed functions;
  its static usages do not reach the dynamic browser-rendering path, which is
  exercised by the CDP action. Independent review remains pending.
- cargo clippy --workspace -- -D warnings passed on the candidate.

## 2026-12-02 - Issue #173 / Release #150 final catalog verification

- Completed only the 51 cases not run before the interruption: 40 passed,
  zero failed and 11 declared skips, exit 0. Together with the preserved
  first 45 passes, all 96 catalog entries are accounted for without repeats:
  85 passed, zero failed, 11 skipped. The normal layout scenario passed at
  1440, 1100 and 900 pixels; the original intermittent cause remains #174.
- The remaining report records zero console errors. Skips require the restart
  failure stub or phone/LAN setup. Three view actions have empty step lists,
  so their PASS labels do not establish detailed assertion coverage.
- Catalog packet SHA256 1f7f4546447b42d64c0850abd5f2d81e81de549edea86d241418b6c66bf31c3c
  binds logs, exact selection, report and independent seven-assertion regression.
  The missing output-directory setup failure is retained separately; no case
  ran in that attempt. Independent source ACCEPT binds d2289350; its integrated
  aeb5eb5 tree is identical. Catalog execution was by the author.

## 2026-12-02 - Issue #81 / Release #150: Unicode recipient matching

- Ported the preserved Unicode case-folding fix onto 888b9f1, including
  #77, #173 and released #171. Names, roles and channel defaults share
  case-insensitive Unicode matching while retaining the existing UI changes.
- Tests were applied first. Historical pre-fix evidence reports both Unicode
  unit cases failed; this integration has not independently rerun red tests.
- Wingbox impact preceded edits against the released-base graph: mentions.rs
  has four direct and 32 total dependents; daemon.rs has 30 direct and 40
  total; mentions_tests.rs has one direct and four total; chats.ts has nine
  direct and 11 total. The graph predates the #77 chat action and does not
  index Cargo manifests. The other #81 files were unchanged by #77 or #173.
- On the composed candidate, cargo test --locked --lib mentions::tests passed
  14/14; cargo test --locked --test admin_messaging channel_ passed 4/4.
  The source-built binary passed seven headless CDP mention, channel and #77
  delivery-reason checks with no failures or skips. Report:
  .scratch/issue-81-evidence/sbqa-report-jOvnJR/report.json.
- cargo fmt --check, cargo clippy --locked --workspace -- -D warnings and
  git diff --check passed. A post-edit single-worker graph rebuild linked
  mentioned_in and resolve to mentions_tests; the graph identifies Control
  as changed but has no call edges for set_default. The admin messaging and
  browser default-recipient flows exercise that path. The graph does not
  identify the added QA action as a changed function. Review remains pending.

## 2026-12-02 - Release #150: prepare 0.8.4

- Compose #77 readable delivery failures, #81 Unicode recipient matching and
  #173 failure screenshots captured before viewport restoration. Product and
  test inputs at 6154616 match the tested developer candidate 65e1eb0 exactly;
  only working-log composition differs. Set package and lockfile to 0.8.4
  and prepare release notes from the user-facing changelog.
- Independent bounded source acceptance covers all three changes. #77 has
  independent single- and grouped-recipient browser checks; #173 has an
  independent seven-assertion headless regression. The author catalog accounts
  for 85 passes and 11 declared skips across two disjoint runs. #81 independent
  runtime QA and exact release CI remain separate gates.
- Existing legacy #77/#81 workflow snapshots lacked developer-role rules.
  Adopted the existing project workflow through supported admin operations
  and requested actual developer handoffs; no global workflow, identity or
  approval guard was changed. Prior evidence and history remain intact.
- Metadata impact queries classify Cargo manifests and Markdown as non-source.
  Original intermittent keyboard-scroll failure remains unresolved in #174;
  screenshot correction does not establish its cause. Publication and installed
  verification are not claimed by this preparation entry.
- Final 0.8.4 local build passed (1m57s); cargo fmt --check, git diff
  --check and cargo clippy --locked --workspace -- -D warnings passed.
  Independent #81 Unicode browser routing/defaults passed 1/1 and mention
  units 14/14. Independent #173 audit verified all nine catalog artifacts.
  Same reviewer performed source review and QA, distinct from implementation.

## 2026-12-02 - Issue #176: release platform policy

- Clarify that macOS patch releases may use Ubuntu for metadata and checksum
  infrastructure; product tests and binaries follow the selected platforms.
  Record root coordination, Terra development and background long-running jobs.
- Selector unit tests: 5 passed. Strict mypy: 2 files passed. actionlint on CI
  and release workflows: passed. These checks do not prove hosted CI or assets.
- Wingbox impact was attempted before edits, but the stale main-checkout graph
  returned an invalid-map node count mismatch during automatic refresh. Workflow
  YAML is outside the graph; the selector is new and unindexed. No graph-based
  dependent or test reachability proof is claimed.
- Earlier CI run 46962666692 included cancelled macOS jobs due to runner
  capacity; its results are preserved and do not verify this candidate.
- Initial platform selector, workflows and release copy were drafted by root
  before the coordination-only instruction and handed to the Terra developer
  for completion. Updated the release-asset verifier to derive its expected
  names from the selector and preserve API size, digest and checksum checks;
  its local fixture exercises patch acceptance and rejects extra or corrupt
  assets. The verifier is release evidence tooling under .scratch, not a
  tracked product or release workflow file.
- Patch CI selects macos-15-intel for the existing test, UI and installer jobs
  after ARM runner acquisition failed; release asset targets remain unchanged.
  The selector's runner-output test failed before this change and passes after.
  Hosted CI must still verify the selected runner and the candidate.
- cargo fmt --check and cargo clippy --workspace -- -D warnings passed.

## 2026-12-02 - Issue #80: responsive discovery

- Move unknown-session discovery out of the serialized request loop. The
  watcher runs forced rounds and the loop resumes each waiting request after
  a sufficiently fresh result; RPC waits are bounded before mutation.
- Keep native peer frames in a bounded queue with listener backpressure while
  discovery runs. The existing pre-validation crash window remains; the native
  protocol does not acknowledge or replay an unsaved frame.
- The process-level status regression failed on a6b6f0a with a one-second
  status timeout and passed on the candidate. A native peer regression failed
  when the first candidate dropped the reply at eight seconds, then passed
  with peer backpressure. Exact logs: /tmp/issue-80-red.log,
  /tmp/issue-80-green.log, /tmp/issue-80-peer-red2.log and
  /tmp/issue-80-peer-green.log. The earlier peer test compile error is retained
  in /tmp/issue-80-peer-red.log.
- Wingbox quick and pre-edit impact queries returned an invalid-map error on
  the stale graph; source inspection and the prior design's graph output were
  used as fallbacks. No graph-based reachability proof is claimed.
- On the 0.8.5 candidate, affected admin messaging, control, messaging,
  routing and usage suites passed 55 tests. The strengthened routing test
  separately passed with 140 unique replies, a full pending queue and a
  concurrent status request. cargo fmt --check and cargo clippy --workspace
  -- -D warnings passed.
- A half-closed caller remains supported. A socket disconnect alone cannot be
  distinguished from a write half-close, so immediate disconnect detection is
  not claimed; pending RPCs expire before the transport read deadline.

## Issue: #110 - Release: #177 - lost Codex restart recovery

Allow a bridge-started Codex client that did not return to be retried on the
same thread or closed. Serialize recovery and close with token claims, retain
pending delivery until discovery resolves the restart, and do not signal the
shared app server. Use the existing Run settings and root and project checks.

The targeted codex_wake stand-in test passed with failed open, discovery held
past the deadline, concurrent retries and retry/close, pending delivery,
lost-root refusals, and rejection of old launch tokens. A failed-open test and
the held-discovery test first reproduced premature refusals. The affected root,
client takeover, restart, pending, uncertainty, and remote permission tests
passed; cargo fmt --all -- --check and workspace Clippy passed. The headless
CDP page check covers lost retry and close confirmation.

The restart preview uses pid 0 for an eligible lost client; the bridge does not
signal pid 0. The private native probe created an isolated Codex app-server,
bridge and owned client, but the client showed a sign-in screen and the thread
unloaded before restart preview. Native retry and close remain unverified. The
owned processes were stopped; no authentication was copied or global settings
changed. Version metadata is prepared for 0.8.6 without publication.

## Issue #67 / Release #178: Codex delivery receipts

Codex queue acceptance remains queued. New socket submissions persist a unique
attempt and exact input before enqueue; only a matching native user-message
client ID and input can establish a receipt. A missing queue item without a
receipt is uncertain and is never automatically resent. The existing CLI
fallback remains available when the socket request was not sent; its unbound
attempt is saved before the CLI runs and cannot supply a native receipt.
Cleanup reservations protect current queue items against concurrent edits.

The released REQ-032 register says queue disappearance proves delivery. This
contradicts the authorized issue's positive-receipt contract; the register is
preserved read-only for its requirement owner to reconcile. The old draft's
no-socket test failure and untested guard remain documented in the issue
history. Local failing-first tests reproduced the false Delivered result,
the temporary cleanup-retry regression and a missing native-ID check; the
corrections were validated with focused tests. Root's owned Codex 0.173 probe
confirmed client-ID and exact-input propagation to native history. Candidate
bridge native acceptance and release gates are recorded separately.

## Issue #67 / Release #178: scheduled cleanup fixture

Intel CI job 143931284258 failed the scheduled cleanup test with no deletions:
the fixture inserted q-old1 and q-old2 after the stand-in acknowledged q-1
and q-2. Cleanup correctly requires the recorded queue item to match. The
fixture now uses the acknowledged IDs and verifies the four enqueue requests
match their messages; the deletion and start-order assertions remain intact.
The focused test passed with both older items removed, cargo fmt --check passed,
and cargo clippy --workspace -- -D warnings passed. Intel CI remains pending.

## Issue #181 / Release #180: capacity diagnosis

Inspected the saved CLI capacity-error receipt and released delivery paths;
the channel tool drops the stored failure reason. Documented a proposed
additive reason field and the checks needed without changing delivery states.
No tests or native queue mutations were performed; historical native version
provenance and implementation validation remain open.

## Issue #93 / Release #180: phone test port retry

The plain phone test retries address-in-use setup failures using the existing
phone test's five-attempt helper pattern. A temporary forced collision failed
before the change and passed with the retry, including its retry log. The
uninstrumented `cargo test --test phone_plain -- --nocapture` passed one test;
`cargo fmt --check` and `cargo clippy --workspace -- -D warnings` passed.
Windows and Linux were not run for this patch.

## Issue #109 / Release #180: observe CI suite inventory

Added a Python inventory checker for the test job's explicit Cargo integration
suite selectors and an observe-only step in the platforms job. The checker
reports missing and unknown suites and exits nonzero; the step retains its
outcome without blocking the job. At base 3d55bfc, the inventory was 24/24.
A copied workflow with the codex_remote selector removed reported it missing
and exited 1. Python script discovery passed 10 tests; ruff, black --check,
mypy --strict and cargo fmt --check passed. GitHub Actions execution and Cargo
clippy were not run locally; this CI-only change avoided the concurrent Rust
build. Wingbox impact was attempted before edits but its stale graph refresh
did not complete. The requirement register has no
specific CI inventory requirement; the new tests use the issue ID pending an
appropriate requirement allocation, rather than mislabeling a product rule.

## Issue #109 / Release #180: CI inventory requirement

Root allocated REQ-063, linked to issue #109, for the observe-only inventory
contract. Each focused Python test now names it. This resolves the earlier
annotation gap; the requirement is draft and does not assert CI execution.

## Issue #88 / Release #180: phone trust-hint QA

The phone trust-hint QA action now uses a Rustls client with an empty root
store, which sends the certificate refusal alert. The original headless CDP
run failed after three TLS EOFs; the updated action passed with the real hint
and dismissal. A connection refusal still fails the fixture. The helper is
unavailable on Windows, where phone TLS is not supported.

## Issue #174 / Release #180: keyboard-scroll diagnosis

Recovered the original CI report and screenshot and compared them with the
corrected capture path. One current headless action passed; a controlled
keydown cancellation confirmed the failing 900px viewport capture and
restoration. The original cause remains unknown, so no behavior was changed.

## Issue #183 / Release #180: macOS stop completion

CI 47025799817 job 143978347044 reported stop success while launchctl still
showed the service. launchd bootout can return before removal; stop and
uninstall now wait for a confirmed missing service or report a bounded failure.
Ownership checks remain in place. Regression tests use a fake launchctl and
cover delayed removal, a service that stays loaded, and unexpected probe errors.
The original CI failure is the behavioral RED; the synthetic test-first run
failed to compile because the injectable helper did not yet exist, rather
than reproducing the old behavior at runtime.
Focused verification: cargo test --lib install::service::tests (4 passed),
cargo test --test shell_daemon separate_bridge_leaves_the_service_alone
(1 passed), cargo test --test shell_daemon uninstall_without_a_service_for_this_home
(1 passed), cargo fmt --check and cargo clippy --workspace -- -D warnings passed.
Hosted CI and installed-service verification are pending release integration.
Independent review found the initial attempt count did not bound a stuck
launchctl child. Stop now applies one deadline to bootout and print and kills
and reaps a timed-out child it spawned. The new fake-launchctl regression
covers a hung bootout and a hung print without touching the live service.
The initial hanging-test run failed at compile time due to the new timeout
parameter, before implementation; it was not a runtime reproduction.
Revised verification: cargo test --lib install::service::tests (5 passed,
including both hanging operations), both isolated-home tests above (2 passed),
cargo fmt --check and cargo clippy --workspace -- -D warnings passed.
Independent review accepted 9dda62a with a bounded source verdict; its
replay passed four stop tests, with compiler provenance not independently
attested. Hosted installer CI and installed-service verification remain open.

## Issue #90 / Release #182: macOS listener inheritance diagnosis

Recorded the 873a46f source and dependency analysis and an owned-process
forced-interleaving probe. The probe exited 0 and showed the inherited
socket after the parent bound it; it does not reproduce an application
race. The independently reviewed diagnosis proposes a separately scoped
fix. No product files changed and no project tests were run.
Independent review subsequently verified pinned Mio and Rust socket-creation
sources; the full Rust spawn implementation was not independently verified,
and the probe was not independently run.

## Issue #184 / Release #182: macOS child descriptor isolation design

Prepared a design-only proposal for child-image descriptor isolation at the
2532a01 source baseline. Mapped daemon and helper ownership, documented the
Rust fallback error-pipe constraint, Apple's explicit spawn file actions,
compatibility tradeoffs and deterministic owned-process and lifecycle acceptance.
No product code, live service or native agent was changed or run. Independent
review and implementation feasibility remain open.
Independent review preparation identified additional Rust fallback cases,
closed-stdio and libc binding constraints, and Tokio's lack of a stable
raw-PID-to-Child conversion. The revised proposal specifies candidate child
ownership and targeted equivalence tests; runtime feasibility remains unproved.
Independent review also identified that Unix pathname unlink/rebind does not
prove the prior socket object was released; acceptance now requires an owned
child descriptor or equivalent object-identity check and a positive control.

## Issue #103 / Release #182: requirements-suite profile

The 873a46f requirements suite passed 11/11 in 10.498 s; isolated case and
phase measurements identify the deliberate 5 s locked-store budget, periodic
fixture discovery and a non-reading fixture inbox during root-role assignment.
An instrumented inbox-drain comparison reduced the assignment from 5158 ms to
154 ms. Historical cross-tree timings remain unverified; no product change or
full-suite, formatter or linter run was made for this diagnosis.

## Issue #108 / Release #182: remote Codex UI QA

Recovered the #82 QA stand-ins against their transcript manifest and added a
private app-server, native/shim/plain clients, MCP wrapper and a CI-catalogued
headless launch, same-thread restart and close/hide scenario. Checks preserve
native approval updates and verify that the server, unrelated control and
held rollout survive the client lifecycle. Original and adapted smoke checks
passed 15/15 each; focused Bun tests passed 6/6 and the CDP action passed 1/1.
Strict TypeScript, cargo fmt, cargo clippy and C/shell syntax checks passed.
Hosted CI and a real Codex installation were not tested.
A temporary `bun add --cwd` unexpectedly modified the parent home package
manifest, lockfile and installed packages. The added manifest dependency was
removed; the prior lockfile and installed-package state cannot be verified.
The exact commands and current hashes are in `incident.txt` under
`.scratch/issue-108-types` at the shared workspace root, not this worktree.

Independent review found a fixture race in `1caa839`: file existence did not
mean its JSON record was complete. The test now waits for a complete newline
within a deadline and reports malformed completed records. The reviewer
observed 3/4 before the fix; two test-first cases failed before implementation,
and the affected tests passed 6/6 afterward.

## Issue #185 / Release #182: 0.8.9 candidate integration

Composed the accepted #90, #103 and #184 evidence with the corrected #108
revision provisionally. Audited source blobs and preserved all log entries;
version metadata and an empty user-facing changelog section prepare 0.8.9.
Independent #108 review accepted 3c8a845; candidate verification, hosted CI
and publication remain separate gates. The home tooling incident and limits are recorded above.
Candidate checks: isolated cargo build --locked, cargo fmt --check, cargo
clippy --workspace -- -D warnings and strict TypeScript passed. Against the
candidate binary, affected Bun tests passed 6/6 and headless CDP lifecycle
passed 1/1. Binary SHA-256 36a564d9d5b5822da71183ea166776e069805a86ce982a7f09aa7800f191c16b;
report SHA-256 219727478d8ae485a9924373b8675ab24ceb589f0e38fbe616f76766a25cbadf.

## Issue #175 / Release #121: Linux service and compatible updates

Route Linux installation through a per-user systemd unit and map the existing
Ubuntu x86_64 release asset. Discover the highest compatible stable published
release across GitHub pages, preserving explicitly configured single-release
URLs, checksum failures and no-downgrade behavior. The Config structure now
records whether the URL was explicitly supplied; the environment contract is
unchanged. Add a dedicated all-platform CI lifecycle check on a disposable
Ubuntu user. Initial updater regression failed 3 of 7 tests with the released
behavior and a provisional first-release selector; after changes, 10 updater,
5 systemd helper, 3 update integration,
10 control integration and 1 client test passed on macOS. Preliminary review
identified incorrect systemd path quoting, executable dollar expansion,
unbounded manager commands and incomplete lifecycle checks. Corrected unit
rendering and subprocess cleanup; strengthened the Linux CI job to verify
loaded paths, stop/restart PIDs, bad checksum preservation and replacement.
The original executable-dollar assertion was corrected against systemd v255
parser behavior. GitHub API pages 1 and 2 returned distinct stable releases.
Ubuntu compile and real systemd lifecycle remain pending the hosted CI run;
they are not claimed as passed locally.

## Issue #187 / Release #121: partial hosted-validation candidate

Set Cargo package and lockfile metadata to 0.9.0 on the accepted issue #175
candidate so the existing selector enables all-platform CI, including the
Linux service lifecycle job. This is a partial candidate for validation; it
does not contain all release #121 issues and is not a publication candidate.
The selector reported three test platforms and four binary targets; its five
unit tests passed. Cargo metadata --locked reports version 0.9.0. No product
build or hosted runtime check was run for this metadata-only delta.

## Issue #187 / Release #121: checkpoint fixture portability

Hosted Ubuntu CI on candidate 304da4d failed the checkpoint fixture: its
ordinary read-only open succeeded because the temporary directory was writable.
SQLite permits a WAL read when it can create sidecar files. The fixture now
removes directory write permission, retaining its assertion that the ordinary
open fails and the immutable fallback returns the committed row; permissions
are restored during cleanup. Production discovery code is unchanged. The
original hosted result remains a failure until a corrected candidate is run.
Source: https://www.sqlite.org/wal.html#readonly
On macOS, the affected discovery tests passed 9/9 and the directly dependent
Codex queue tests passed 2/2. The separate Linux systemd lifecycle and Windows
test and installation jobs passed on 304da4d; the corrected Ubuntu test remains
unverified until hosted CI runs it.

## Issue #54 / Release #121: observe resource headroom

Added non-blocking resource observations for starts and restarts, saved
thresholds, project-aware previews, status and session listings. The Run tab
shows the readings and settings. Unknown or insufficient readings are logged
with the observation timestamp, version and thresholds; starts continue.
Windows uses a separate CPU sampling baseline. Enforcement is deferred to
issue #186 after the observation period.

Verification on macOS: sampler unit tests 8/8; headroom model 9/9; sampler
and settings integration 1/1 each; spawn suite 8/8 and updated low/unknown
start and restart regression 1/1; unknown-headroom pid-0 recovery 1/1; phone
privacy 1/1; affected control and usage binaries passed; fmt and workspace
Clippy passed. Headless CDP Run, project preview and stand-in start passed
1/1, with report SHA256
10f9556125158b4b9cd9cb9267baf0b86a9d7e5e5814de63ffb1ff17016dad2b.
The channel-start CDP scenario also passed 1/1 with report SHA256
f9e7b8e18a0c98e00130a2a0ce6afbbfab29f67c2dd8384cb46f4d8bd01fe0d3.
The normal Windows cross-check failed because Windows C headers were absent.
A separate Rust-only Windows target check passed with a host SQLite search
path solely for type checking; Windows linking and runtime remain unverified.

Issue: #54. Release: #121. Strengthened the CPU-history regression to run the
production timer while polling the host and verify separate sampler ownership
and sample timing. A temporary counterfactual that sampled the host system
failed the ownership assertion; the restored implementation passed locally.
The counterfactual and its original failure are retained in the issue evidence.
Native Windows execution remains unverified.

## Issue #98 / Release #121: enforce WIP on self-verdicts

Refuse a session's own NOT PASS return when it would give that session a
second active issue, while preserving independent and user returns to a
historical assignee. Cover refusal of a third hold after a workflow remap.
The role-aware SQLite regression failed before the fix because the self-move
was accepted, then passed afterward. The affected store and domain tests
passed 8 and 20 tests respectively; cargo fmt --check and workspace Clippy
passed. The isolated daemon assignment-rules workflow passed one test; it
does not independently reproduce the self-verdict case.

## Issue #187 / Release #121: partial release integration

Compose the accepted Linux and update candidate with the cumulative resource
headroom and WIP-verdict changes. Preserve release override provenance, headroom
wiring, both Cargo metadata changes and the earlier issue evidence. This remains
partial release validation; other release issues are not included.
On macOS, integrated unit checks passed: WIP 20, SQLite WIP 8, sampler 9,
phone permissions 17, updater 10 and systemd helpers 5. Integration checks
passed: control 10, headroom 9, sampler 1, settings 1, spawn 8 and update 3.
Cargo metadata --locked, cargo fmt --all -- --check, git diff --check and
cargo clippy --workspace -- -D warnings passed. The usage::headroom unit filter
matched zero tests; the headroom integration binary above exercised its model.
Hosted all-platform checks on the combined candidate are still required.

## Issue #187 / Release #121: Windows test import correction

Hosted Windows CI on integrated candidate afc07a9 failed strict Clippy because
an unconditional Sampler import was unused when the sole test was excluded by
cfg(not(windows)). Move the import into that test; its assertions and the
strict lint remain unchanged. Preserve the original failed run 47063891316 and
its Windows job log; a corrected Windows hosted run is required.
Local macOS sampler test passed 1/1; fmt and workspace all-target Clippy passed.

## Issue #187 / Release #121: hosted headroom coverage

The existing observe-only suite inventory reported headroom, headroom_sampler
and headroom_settings missing from the CI test matrix. Add all three to the
existing matrix command, retaining its platform selector and existing policy.
The local inventory changed from expected 27, selected 24 to 27 of 27; its
10 unit tests passed. YAML parsing and bash syntax checks passed. The sampler
integration test remains excluded on Windows; hosted platform execution for
this correction is pending.
