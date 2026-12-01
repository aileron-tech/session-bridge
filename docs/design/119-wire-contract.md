Issue #119 wire and lifecycle contract
=====================================

REQ-059. Implemented wire and lifecycle contract for issue #119 / release #121.

Existing workflow JSON
----------------------

Add `delivery` (default `[]`) to `Workflow` alongside states/transitions. Each
step is `{id,label,state,roles,depends_on,required,independent_of_owner,assignee}`.
Steps belong only to open, non-release, non-final states, so a required check
can run before release entry. Ids use the existing StateId syntax. Defaults: roles/dependencies empty,
required true, independent_of_owner false. A step is execution within its
state; dependencies must be within the same state. Across-stage ordering is
already expressed by FSM transitions. This keeps readiness acyclic without
inventing an ordering for a cyclic FSM. Limits: 100 steps, 100 dependencies
per step, labels 1..100 characters, roles use current workflow role limits.

Default selection is the existing default_workflow. Saving a project's
workflow through user_save_workflow creates/updates its override. A page
"Use default" action saves the current built-in definition explicitly using
the existing optimistic workflow version and removed-state mapping. It does
not edit any other project or invalidate an issue's existing evidence.

Issue tools
-----------

`show_issue(number)` adds `playbook` with:
- version (monotonic integer), configuration_version and configuration;
- generation and source_revision (null before work is bound to a revision);
- steps (id, execution, approval_hold) and events.
The issue view also carries ready_steps, handoffs and export_warning alongside
playbook. Empty optional view fields are omitted; an export warning gives a
recovery instruction and never changes the committed result.
The current issue.state is shown once on the existing issue view, not copied
as a second authoritative field of the stored playbook.

`update_issue(number, playbook, note)` is mutually exclusive with ordinary
field edits. `playbook` is a tagged operation with `action` and
`expected_version`:
- set_revision: revision (1..200 printable characters); owner or admin user;
- start: step, generation, configuration_version, source_revision,
  target_session_id; caller must be exactly that currently assigned native
  session, with matching pinned generation/configuration/source, configured
  role/independence and existing transactional holding/WIP checks. Refreshing
  aggregate CAS does not make an old generation claim valid;
- complete: step, attempt_version, source_revision, result (pass/not_pass),
  evidence (1..4000 characters);
  only the caller that started this attempt or admin user;
- block: step, kind (product/environment/approval/scheduling/release_order),
  reason (1..4000); assigned running caller or eligible caller of a ready step;
- retry: step, reason; eligible caller, only failed or non-approval blocked;
  running attempts require admin recovery; records a new pending attempt.
Every operation requires note (1..4000), a current version, and a known issue.
The daemon derives project, live caller, roles and timestamp. Payloads cannot
set those. No new MCP tool; the existing update_issue schema gains one optional
object. Unknown properties and incomplete operation variants refuse.

Admin-only issue operations
---------------------------

`user_update_playbook(project,number,operation,note)` uses the authenticated
admin path and the same CAS/reducer. In addition to the above:
- release_hold: step, expected_version; preserves evidence/attempt history;
- adopt: expected_version, configuration_version; adopts the current selected
  project configuration only if its version matches, resets execution and
  retains holds; removing a held step refuses;
- interrupt: step, expected_version, reason; marks a running attempt blocked
  for scheduling without sending signals or stopping any native process.
No session, phone, LAN or control-socket path invokes these as the user.

Atomicity and attempts
----------------------

Configuration, execution and events are one playbook aggregate in issues.db.
Every accepted operation increments its version once and appends one event.
Rejected/stale operations append nothing. Attempt identity is the start event's
version, owned by the derived caller. Complete requires both aggregate
expected_version and the exact running attempt_version and source_revision.
Refreshing aggregate CAS never authorizes an older attempt result: even the
same actor cannot complete replacement attempt B with attempt A's token.
Running block and admin interrupt also require the running attempt_version;
a ready-step block has no attempt token and refuses when the step is running.
Independent parallel steps may refresh the playbook version after a conflict;
they never silently replay a completion.

Evidence invalidation never removes an approval_hold. Starting or completing a
held step refuses regardless of source/configuration version. Required skipped
steps do not satisfy gates; only an admin may skip an optional step with reason.
The backend stores events append-only and never executes a configured command.
An admin-only skip operation takes step, expected_version and reason; required
or approval-held steps cannot be skipped. start/complete/block/retry need a
bound revision. set_revision refuses empty or unchanged revisions. Only admin
can interrupt running work; roles alone cannot take over another attempt.

Lifecycle and adoption
----------------------

An issue's playbook snapshots the workflow/configuration version. New issues
snapshot the selected project configuration. Existing issues are initialized
from their project's configuration by the migration path without fabricating
historical execution/PASS. An explicit admin adoption changes the snapshot;
ordinary workflow saves do not rewrite configured delivery snapshots or evidence.
For legacy workflows with an empty delivery plan, existing workflow-save/remap
behavior remains; there is no step evidence to reinterpret. Configured plans
remain pinned and incompatible state remaps refuse until explicit adoption. A configured playbook refuses a project save that maps away its current state.
Move it to a shared state and explicitly adopt the selected configuration first.
Empty legacy plans retain the existing project-save/remap behavior. Project
saves use the existing workflow-version CAS; explicit adoption additionally
uses the playbook version and selected configuration version. Adoption refuses
running attempts, a missing current state, or removing a held step; it preserves
other holds and invalidates execution evidence. No issue_versions field or
implicit fleet adoption is introduced.
The same workflow pure functions validate the snapshot and its moves: no second
FSM engine is introduced. Board/detail views expose the issue's pinned version
and allowed moves; project config shows the current default/override.

A workflow containing required delivery steps must define a release state;
otherwise validation refuses. Empty and optional-only plans retain existing
no-release workflow compatibility.
Validation rejects paths from start to release that avoid a required step's
state (reachability with that state removed). An acceptance move requires its
current stage's required steps passed.
A move is a rejection only when its declared guard requires not_pass; a
cancellation is a declared reason-guarded move to a non-release final state.
Providing not_pass to an arbitrary transition does not bypass step checks.
Entering a stage resets that stage's execution records for a fresh visit,
preserving holds and prior events. A source revision change invalidates all
execution records. A common predicate checks all required steps across the pinned plan on any
entry to release, not just the last stage. Existing role/WIP/release guards
remain. Publication checks only linked issues it advances; cancelled issues
remain excluded. Close is never recorded as PASS. Direct ordinary release
moves use the same predicate.

Every bulk move, publication and active-owner/WIP check resolves each issue
against its own pinned workflow inside the same transaction. Open-state,
release participation, move guards and active work cannot be classified using
the latest project workflow or another issue's snapshot. All affected issues
are validated before any writes; one refusal rolls back the entire operation.
Project-level WIP capacity uses the selected project configuration while
occupancy includes each issue whose own snapshot classifies it as active.

Mixed-version release issues must agree on the release-state id before a
release card can publish. Otherwise publication refuses naming the issues and
requires explicit adoption; it never silently maps them or discards history.

Initialization and schema compatibility
---------------------------------------

The existing migration mechanism adds playbooks and append-only event tables.
Missing playbooks are initialized in one transaction before the store opens.
The initialization event names the system/migration, not a historical actor,
and records no completed work. Normal issue creation writes its snapshot in
the same transaction. A missing row after migration is an integrity error,
not an empty-plan fallback. Release cards keep their existing release FSM;
their linked issues own delivery playbooks.

Existing tool arguments remain valid. Omitting playbook performs an ordinary
update. Combining playbook with other field edits refuses. Expected playbook
version is mandatory, separate from the issue history version. A successful
operation increments both once. Admin operations use the same reducer and
transaction; privilege comes from the authenticated page, never a payload flag.

Targeted pipeline handoffs
--------------------------

The user's additional requirement is direct peer-to-peer messaging only to the
target agent, following the delivery chain. This applies to pipeline-generated
work messages; it does not remove the user's existing general channel UI.

Each delivery step declares assignee: owner, reviewer or qa_owner. This resolves
through the issue's local assignments to exactly one live parent session whose
role satisfies the step. Resolution captures its exact session_id, never merely
a display name. An absent/ambiguous/ended/wrong-role target produces a visible
routing blocker, never a broadcast, root fallback or automatic new session.
The property panel edits this assignment and shows its resolved recipient.

On completion, an accepted stage move or authenticated admin recovery, ready steps produce durable
handoff intents in the same transaction as the playbook event. Each intent
names issue, step, configuration version, source revision, stage/attempt
generation, sender session id and exact target session id. A step becoming ready
again in the same generation produces no duplicate. The sender is the actual
session responsible for the accepted event. Authenticated admin actions retain a
user-origin marker and use the existing direct UserSend path, which derives the
real bridge user identity; they never impersonate an agent sender.
Same-agent successors remain ready locally; no self-message is sent.

A daemon adapter drains pending intents after commit and on restart, using the
existing direct Send/UserSend paths and durable message store. A peer sender may
have exited: its registered local parent identity and project are checked against
the persisted bridge registry. Only the assigned destination must remain live. It rechecks the pinned
source/configuration/generation, readiness and exact target assignment before
sending. Stale intents become superseded; they are not redirected to a new
agent. Explicit assignment changes can create a new intent for the new target
only while the old intent is definitely unsent. A dispatched/uncertain intent
requires inspection before any manual replacement, retaining history. Uncertain
or dispatching intents suppress automatic replacement across generations too;
ready work can still be claimed explicitly after reading the current issue.

Before crossing into Send, persist dispatching. Persist the returned receipt
and message id when known. A crash or lost reply in dispatching becomes
uncertain, never an automatic retry. Pending intents are retryable only before
that boundary. No channel routing, mentions expansion, team fanout or paired
project discovery is used. Each actual send has exactly one recipient. Unresolved intents are
reconciled during the regular drain when the live roster changes. Resolution checks
the original generation, configuration, source and current step readiness, retains
the original sender, and resolves only that step's current exact assignee. Stale
intents become superseded. Reconciliation changes routing state only and preserves
cross-generation dispatching/uncertain suppression and single-send deduplication.

The message carries a compact structured handoff plus evidence references and
states that it is a pipeline notification, not additional user approval. The recipient reads the current
playbook and claims the matching ready step with CAS. Stale configuration/source
or generation cannot start work. Queued, delivered and step completion remain
separate states; a transport receipt never passes a check or moves an issue.
Unrelated ready branches retain their own addressed intents; failure of one
branch or recipient cannot block another independent branch.

Execution policy
----------------

The user explicitly removed procedural blocking rules: design review and PM
slot grants are not permissions required before implementation. Resolve review
findings through implementation and verification. Failed checks block only
work that depends on their result; retain truthful aggregate outcomes. Native
approval holds, exact recipient checks and uncertain-send handling remain.
