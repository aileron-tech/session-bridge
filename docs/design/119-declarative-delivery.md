Declarative delivery and issue playbooks
======================================

Issue: #119. Release: #121 (legacy #105). Requirement: REQ-059.
Base: github/main 593056e674ae1f99c887ba1bbc57ffb2498f12da.
Status: implemented under the user's instruction to fix and remove procedural blockers.
Normative payloads and lifecycle: [wire contract](119-wire-contract.md).
Behavioral scenarios: [acceptance](119-acceptance.md).

Problem and scope
-----------------

A failed check currently stops independent work through coordinator messages.
The issue board cannot reconstruct executable next steps or evidence provenance.
The bridge owns a declarative delivery plan and persistent execution state so
readiness follows dependencies, rather than a PM's temporary grant.

The user's latest decision is authoritative: each project can override its
workflow on its project configuration page; today's workflow is the default.
This replaces #94's shared-only direction for this feature. #94's migration is
not a prerequisite. This change does not implement #85's automatic session
creation/closure or #34's arbitrary command execution. Agents run work and report
results; existing user approval boundaries remain.

Boundaries
----------

System: the local Session Bridge and existing native sessions.
Container: the daemon owns project stores; the browser and MCP are adapters.
Component: workflow and playbook validation/reducers are pure Rust. IssueStore
owns atomic persistence; daemon adapters derive caller identity and project.
Code: src/workflow.rs remains the FSM owner. New delivery modules own step
configuration and execution, with no I/O in their domain functions.

Contract
--------

The existing workflow JSON gains optional delivery configuration. Omission uses
an empty step plan and preserves current workflow behavior. A configured plan
contains steps with id, label, state, roles, depends_on, required, and
independent_of_owner, and assignee. State ids refer to the owning workflow. Step ids are
unique; dependencies are acyclic and reference existing steps within the same state;
inter-stage ordering belongs to the FSM. Every required step state must dominate
the release state: removing that state makes release unreachable from start.
A required plan must have a release marker. Configurations permitting shortcuts around required stages are refused. At most 100 steps, bounded text
and dependency lists. Unknown fields and invalid configurations are refused.

Each issue has a playbook stored transactionally with its issue history.
New issues snapshot the selected configuration; migration initializes existing
issues without inventing PASS. The existing workflow engine evaluates snapshots.
Detail/board/move paths use the issue snapshot, not the latest project workflow.
Configured playbooks retain their snapshots when the project workflow changes.
A project save that maps away a configured issue's current stage refuses; move
it to a common state and explicitly adopt the selected configuration first.
Legacy empty plans retain existing workflow-save/remap behavior. Adoption is
bound to the playbook and selected configuration versions. An issue's
configuration snapshot and workflow version are pinned when initialized;
configuration edits affect new playbooks, not completed evidence. An explicit
user migration is required to adopt a new plan for an existing issue. Migration
records the old/new version and invalidates execution evidence; it never silently
reuses a PASS. Adoption is admin-user-only. An adoption that removes a step with
an unresolved approval hold is refused atomically; the user must release the
hold explicitly before removing that step. The issue row remains the sole authority for SDLC state.

Playbook fields: configuration_version, configuration snapshot, source_revision,
version, steps and events. Step states: pending, running, passed, failed,
blocked, skipped. Ready is computed from the issue stage, prerequisites and
current results. Blocker kinds: product, environment, approval, scheduling,
release_order. Failed/blocked steps only block their descendants. Required steps
must pass before leaving their stage along an acceptance transition. Rejection
requires a declared not_pass guard; cancellation is a reason-guarded move to a
non-release final state. Caller-supplied not_pass alone cannot bypass checks.
The common move predicate checks all required steps on entry to the release
state, for ordinary moves and release publication. Publication checks only
linked issues it actually advances; cancelled nonparticipants remain excluded
and are never counted as PASS. Bulk publication and active-owner/WIP guards
resolve every issue using its own snapshot in the same transaction; no old
active stage disappears because the current project workflow lacks it.

The existing show_issue response adds playbook, including ready steps and
missing transition requirements. update_issue accepts an optional playbook
operation, mutually exclusive with ordinary field edits: set_revision, start,
complete, block, retry. Operations carry expected_version. Completion includes
step, attempt_version, source_revision, result and evidence; both the running
attempt token and aggregate version must match. Role/owner checks use the live caller. Identity,
project, timestamp and role are never accepted from an agent's payload.
Evidence is bound to source_revision. A revision change resets all execution
results and requires a note, but preserves every unresolved approval hold.
Approval holds are persisted separately from execution results: source changes,
plan adoption, retries, stage changes and restart cannot clear them. set_revision
is allowed for the issue owner or admin user; it refuses while work is running
unless the admin user explicitly interrupts it, preserving the prior attempt.
Running steps survive restart and are not retried
automatically; an explicit retry records the interrupted/failed attempt.
Approval-blocked steps can only be resumed by the user on the admin page.
Agent messages and PASS reports never constitute approval. The authenticated
admin-only release_hold operation requires expected_version, step and note,
clears exactly that hold, and appends exactly one event. A repeated stale release
is refused. Independent steps remain eligible while that hold exists.

Persistence and export
----------------------

Use the existing IssueStore migration mechanism; no live database editing.
Playbook updates, issue version/history and append-only delivery events commit
in one transaction. Stale versions refuse without writes. Project identity and
private permissions come from project_store::project_dir.

Readable derived exports live at <project-home>/issues/<number>/playbook.json
and events.jsonl. They are generated from committed state and replaced
atomically per file, carrying a common version. They are never imported or read
as live state. An export failure is surfaced as an export warning after a
successful database commit; it does not invite blindly replaying the operation.
Reads/restart can regenerate exports. The database remains recoverable even if
exports are missing or corrupt.

Project configuration UI
------------------------

The Projects page opens the selected project's workflow configuration. Current
workflow is the default; saving creates a project override. The SVG editor uses
Camunda-style blocks, selectable transition arrows and a property panel. Users
add/remove stages and connections and edit roles, guards and delivery steps.
Diagram and JSON represent the same configuration. Keyboard controls accompany
pointer interactions; labels are text nodes, not markup. Save is explicit and
version-checked. BPMN import/export and an external BPMN engine are out of scope.

Verification
------------

Pure tests: validation, cycle detection, dependency readiness, all step
transitions, role/independence checks, revision invalidation, stale updates.
Explicit bypass regression: block for approval, change revision as owner, try
start/complete/retry and confirm the hold persists; adopt a plan retaining the
step and confirm the hold persists; reject removal of its held step. Only the
admin release_hold permits progress. Repeat after restart while verifying an
independent branch can still run.
Store tests: migration, restart persistence, rollback, append-only history,
per-project isolation, explicit adoption and export recovery.
Adapter tests: derived caller/project, user-only configuration and approval
resume, existing tool compatibility, ordinary and release move guards.
Browser: edit a project-specific SVG workflow, save/reload, verify another
project stays unchanged; keyboard selection and visible validation errors.
Regression: reproduce independent check progress after one product/environment
failure, without converting the aggregate result to PASS.
Run affected tests only, cargo fmt --check and one final workspace Clippy.

Pipeline messaging
------------------

Pipeline work follows the declared successor chain with direct, single-recipient
peer messages only. The wire contract defines exact target resolution, durable
handoff intent, stale-generation checks and uncertainty handling. The existing
message queue remains the transport owner; no broadcast fallback is introduced.
Only independent branches explicitly present in the plan can progress in
parallel, each with its own target. Message delivery never completes a step.
