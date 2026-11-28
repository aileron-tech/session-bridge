# REQ-048: Configurable issue workflow, requirements detail

Status: spec locked; D-1..D-7 confirmed by master as recommended (architect-1; requirements-1 is closed). Tracked as
#12. Register entry: [requirements.md](requirements.md) REQ-048. Amends
REQ-043 (issues): its states, moves and exit checks become the default
workflow.

## Problem

REQ-043 hard-codes the SDLC: seven states, a fixed move table and fixed exit
checks. The user asked: "SDLC steps should be configurable; there should be
guard rules to move an issue from one state to another (guardrails); the SDLC
configuration should be visible as a graph image."

## Scope (v1)

- One workflow per project: states, allowed transitions, and a guard per
  transition. Today's REQ-043 workflow is the default.
- Validation of a workflow before it is saved.
- Issues keep working across a workflow change, with a defined rule for
  issues in a removed state.
- The guards are checked in the pure domain, replacing REQ-043's hard-coded
  checks.
- The admin page shows the workflow as a graph (inline SVG, no third-party
  library) and lets the user edit it.

Out of scope v1: per-issue-type workflows, sharing a workflow between
projects, time-based guards, guards on edits (only moves), automatic moves,
and import or export of a workflow file.

## Workflow

| Part | Rule |
|---|---|
| state id | `[a-z][a-z0-9-]{0,31}`, unique; kept on issues and in history; never renamed (its label is) |
| state label | 1..40 characters, shown on the board and in the graph |
| start | exactly one state; new issues are created in it; it is open |
| final | a state with no outgoing transition; at least one |
| open | per state; open issues are listed by default and keep blocker marks (REQ-043's "neither released nor closed") |
| transition | from a state (or from every open, non-final state: `any open`) to another state; no duplicate pair, none out of a final state, none to itself |
| guard | per transition, see below |
| limits | at most 20 states and 80 transitions |

Validation (all errors reported together, nothing saved on any):

- V-1 exactly one start state, and it is open;
- V-2 at least one final state; a final state has no outgoing transition;
- V-3 every state is reachable from the start state;
- V-4 from every non-final state some final state is reachable (no trap);
- V-5 ids, labels, limits and transition endpoints as in the table;
- V-6 every guard's values are known (results, role names may name roles
  that no longer exist; that is a warning, not an error).

## Guards

A guard lists what a move along the transition needs. Every move always needs
a non-empty note (REQ-043); a guard can only add to that.

| Guard item | Meaning (refusal text names it) |
|---|---|
| `note_label` | `note` or `reason` (how the note is asked for and named in a refusal) |
| `result` | `pass` or `not_pass` required, or none |
| `evidence` | evidence text required |
| `commit` | a commit required |
| `criteria` | the issue has at least one acceptance criterion |
| `owner` | the issue has an owner |
| `not_owner` | the moving session is not the issue's owner (the user is never the owner) |
| `roles` | the moving session holds one of these roles (REQ-026); empty means any session; the user on the admin page is never refused by roles |

The default workflow is REQ-043's table, so REQ-043's behaviour and tests are
unchanged:

| From -> to | Guard |
|---|---|
| defined -> in-progress | criteria, owner |
| in-progress -> review | - |
| review -> qa | result pass, evidence, not_owner |
| review -> fix | result not_pass |
| fix -> review | - |
| qa -> released | result pass, evidence, commit |
| qa -> fix, released -> fix | result not_pass |
| any open -> closed | note_label reason |
| released -> closed | note_label reason |

States: defined (start), in-progress, review, fix, qa, released (not open),
closed (final, not open). Released is not open, so `any open` does not cover
it; the explicit `released -> closed` keeps REQ-043's "any state but closed
may close".

## Changing a workflow

- Only the user on the admin page saves a workflow (D-2). Sessions read it
  (the allowed moves and their guards come with `show_issue` and the board).
- A save carries the workflow's version; a stale version is refused (HTTP
  409) and nothing changes.
- Removing a state that holds issues needs a mapping `old -> new state` for
  each such state; without it the save is refused naming the states and
  their issue counts. With it, the save and the moves of those issues happen
  in one transaction; each moved issue gets one history entry (kind
  `workflow`, who `user`, note "workflow changed: <old> removed").
- Removing or changing transitions or guards moves no issue; the next move
  follows the new workflow.
- Every saved workflow is kept with its version, who and when (an
  append-only `workflow history`); the page shows the current one.

## Graph

- The admin page draws the workflow as inline SVG built by its own script:
  states as nodes (start and final marked, not-open states styled apart),
  transitions as arrows labelled with their guard (`PASS, evidence, not
  owner`, `roles: reviewer`), back edges curved.
- Layout is computed by a pure function (layers by the longest path from the
  start on the graph without back edges; nodes ordered to reduce crossings):
  the same workflow gives the same drawing.
- All labels are SVG text nodes (no markup from data). A text list of the
  same transitions sits beside it for screen readers.
- "Save as SVG" downloads the drawing.

## Acceptance criteria

Workflow and guards (pure; unit and property tests):

1. AC-1: The default workflow equals REQ-043's states, moves and checks; all
   REQ-043 tests pass on it with their assertions unchanged. The change to a
   workflow-defined state id lands first as its own refactor commit with no
   behaviour change: there, REQ-043's tests change only in types and call
   shapes (each hunk reviewed for that), and no REQ-043 test changes after it.
2. AC-2: Validation reports each of V-1..V-6 with the state or transition
   named; a valid workflow passes; property test: for random workflows,
   validation passes exactly when V-1..V-5 hold (checked by a naive search).
3. AC-3: A move along a transition succeeds when its guard holds and is
   refused naming the missing item otherwise; a move with no transition is
   refused naming the pair; no move leaves a final state.
4. AC-4: The roles guard refuses a session without a listed role, allows one
   with it, and never refuses the user; `not_owner` refuses the owner only.

Storage and change (daemon tests on `issues.db`):

5. AC-5: A project without a saved workflow uses the default; a saved one
   survives a restart; `issues.db` from REQ-043 (schema 1) is migrated once
   and its issues are unchanged.
6. AC-6: A save with a stale version is refused (409) and nothing changes; an
   invalid workflow is refused with every error and nothing changes.
7. AC-7: Removing a state that holds issues without a mapping is refused
   naming it and its count; with a mapping, the issues move in the same
   transaction with one `workflow` history entry each; a fault before commit
   leaves workflow and issues unchanged.
8. AC-8: The control socket, MCP and a phone cannot save a workflow.

Interfaces:

9. AC-9: `show_issue` and the board's cards list the allowed moves from the
   issue's state with their guard items; `move_issue` refusals name the
   guard item.
10. AC-10: `list_issues` default lists the workflow's open states.

Admin page (qa/ e2e, headless):

11. AC-11: The Issues tab shows the project's workflow as an inline SVG graph
    with every state and transition and the guard labels; the same workflow
    draws the same SVG; a label with markup is shown as text.
12. AC-12: The user adds, relabels and removes states, adds and removes
    transitions, and edits guards; the page validates before saving and
    shows each error at its state or transition.
13. AC-13: Removing a state with issues asks for the target state of its
    issues on the page (no browser dialog) and shows how many move.
14. AC-14: "Save as SVG" gives the drawing as a file.

## Decisions (confirmed as recommended)

- D-1 Storage. Recommend: in `issues.db` (schema 2: tables `workflow` and
  `workflow_history`), so a workflow change and the moves of issues in a
  removed state commit in one transaction. Alternative: a `workflow.json`
  beside it; rejected, because two files cannot change atomically and a file
  edited outside the bridge would skip validation.
- D-2 Who edits. Recommend: the user on the admin page only. The workflow is
  the agents' guardrail; an agent changing its own guardrails defeats it.
  Sessions read it.
- D-3 Removed state. Recommend: an explicit mapping, required before the
  save; no "orphan" state. Alternative: move them to the start state
  silently; rejected (silent).
- D-4 `any open`. Recommend: a transition source meaning every open,
  non-final state, so "close from anywhere" stays one line and stays true as
  states are added.
- D-5 The user and roles. Recommend: the user is never refused by `roles`
  (the user is not a role holder), but the field guards (result, evidence,
  commit, criteria, owner) apply to the user as today.
- D-6 Graph. Recommend: the page's own SVG layout (layered, deterministic),
  no library: the admin page's CSP and the bridge's rule of no third-party
  hosts. Alternative: Mermaid or Graphviz in the page; rejected (a large
  vendored library for one drawing).
- D-7 Phone. The phone shows no workflow in v1 (REQ-036, REQ-047 unchanged).

## Trace

No test covers REQ-048 yet. Planned:

| AC | Test (to write, annotated `/* REQ-048: ... */`) |
|---|---|
| AC-1..AC-4 | `src/workflow_tests.rs` (unit + property); REQ-043's tests unchanged |
| AC-5..AC-8 | `src/issues/store_tests.rs`, `tests/issues.rs` |
| AC-9..AC-10 | `tests/issues.rs` (MCP) |
| AC-11..AC-14 | `qa/domains/workflow.ts`, headless; the layout function unit-tested with bun |
