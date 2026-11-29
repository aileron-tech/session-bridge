# REQ-052: Release cards, requirements detail

Status: decisions D-1..D-9 and the freeze and barrier rules confirmed by
master as recommended (2026-11-28). Board: #10 (requested as #18). Register entry:
[requirements.md](requirements.md) REQ-052. Builds on REQ-043 (issues) and
REQ-048 (configurable workflow); design by architect-1 after confirmation.

## Problem

The user asked: "project manager should have a special card/epic 'release'
with linked issues to release. It should work like a freeze or barrier for
the next issues." Today a release is an ordinary issue (#9 "Release 0.6.1")
with its members named in its next step. Nothing stops an unrelated issue
from reaching `released` during a release, nothing records which issues a
release carries, and nothing keeps a release from being marked done while
one of its issues is still open.

## Scope (v1)

- A release card per release: a version, its linked issues, a fixed
  lifecycle `planning -> frozen -> released`, plus `closed` to abandon it.
- Freeze: a frozen release takes no new issues; an issue leaves it only with
  a note.
- Barrier: while a release is frozen, no other issue enters the release
  state. The release is published only when every linked issue is ready, and
  publishing moves the linked issues into the release state together, in one
  transaction.
- Who may create, freeze, publish or close a release.
- MCP through the existing issue tools; the board shows releases with
  progress.

Out of scope v1: several frozen releases at once, release branches or tags,
anything git does (publishing records, it pushes and publishes nothing, as
REQ-043), release notes or changelog generation, the phone, paired laptops,
cross-project releases, and a configurable release lifecycle.

## Model

| Part | Rule |
|---|---|
| release card | an issue of kind `release` (D-1): number `#N` from the same sequence, title, acceptance criteria, owner, next step, blocker, history, search, as REQ-043 |
| kind | `issue` (default, every existing issue) or `release`; set at creation, never changed |
| version | release cards only, required: 1..40 characters of letters, digits and `. - + _`, starting with a letter or digit; unique among the project's release cards, a closed one included |
| link | an issue names at most one release by its version in its `release` field (D-2); the link is stored only there; a release card cannot name a release |
| release states | `planning` (start), `frozen`, `released` (final), `closed` (final); fixed, not the project workflow (D-3) |
| release state of the workflow | the issue state that issues are released into: a workflow state marked `release` (REQ-048 amendment); the default workflow marks `released`; at most one per workflow; without one, a release's barrier and publish are refused, naming the missing mark |

Linked issues: the issues whose `release` names the version. Ready: a linked
issue that is closed, or is in a state with a transition into the release
state. Progress: ready of linked, and released of linked.

## Release moves

| Move | Who (D-5) | Needs besides a note |
|---|---|---|
| create (planning) | release managers | version |
| planning -> frozen | release managers | at least one linked issue; no other frozen release in the project (D-6) |
| frozen -> planning | release managers | a reason |
| frozen -> released (publish) | release managers | result PASS, evidence, commit; every linked issue ready (the barrier); each linked open issue's own guard into the release state holds with the publish's result, evidence and commit |
| planning or frozen -> closed | release managers | a reason |

Release managers: a session acting as the `project-manager` role, a session
that holds root (REQ-028's holds_root; the root role name alone does not
count), and the user on the admin page. Any other session that tries is
refused naming the roles.

Publish, in one transaction: the release card becomes `released`; every
linked issue that is not closed moves into the release state with one history
entry each (who: the publisher, note "released with #N <version>", the
publish's result, evidence and commit). When any linked issue is not ready,
or its guard fails, nothing changes and the refusal lists each such issue
with its state and the missing item.

Close: the release card becomes `closed`; the `release` field of every linked
issue that is still open is cleared, with one history entry each ("release #N
<version> closed: <reason>"). Released issues keep their link as the record.

## Freeze and barrier rules

1. Linking (setting `release`) to a planning release: any session that may
   edit the issue (REQ-043), and the user. The issue must be open and not in
   the release state.
2. Linking to a frozen, released or closed release is refused, naming the
   release and its state.
3. Unlinking from (clearing or changing `release` away from) a frozen release
   needs a note and a release manager; the note goes into the history of both
   the issue and the release card. Unlinking from a planning release is an
   ordinary edit (for the user; for sessions see A-3 B-7 and D-29).
4. An issue linked to a planning or frozen release never moves into the
   release state on its own; the refusal says it is released with #N
   <version>. It moves freely between other states.
5. While a release is frozen, an issue that is not linked to it cannot move
   into the release state; the refusal names the frozen release ("waits for
   the next release").
6. Without a frozen release, an unlinked issue moves into the release state
   as before (REQ-043, REQ-048): projects that use no release cards behave
   exactly as today.
7. A release card takes no workflow move (`move_issue` on it accepts only
   the release states) and an issue takes no release state.
8. Reopened after release (D-10): an issue of a released release may move
   out of the release state as its workflow allows (for example `released
   -> fix`). The move is recorded in the release card's history too ("#N
   reopened: <note>"); the card stays `released` (final) and its progress
   shows the issue as reopened ("n of m released, k reopened"), not as
   released. The issue keeps its link as the record; to ship the fix it is
   linked to a planning release (allowed, since it is open and not in the
   release state; the old link stays in its history) and follows rules 1-6
   like any issue. Back in the release state without a new link, it counts
   as released again for its old release.

## Interfaces

- `create_issue`: optional `kind` (`issue` default, `release`) and `version`
  (required for, and only allowed with, `release`); optional `release` (a
  planning release's version) to link at creation.
- `update_issue`: optional `release` (a version; `""` clears) under the
  freeze rules; `version` cannot be changed.
- `move_issue`: on a release card, `to` is `planning`, `frozen`, `released`
  or `closed`, with the checks above; the result lists each moved issue.
- `list_issues`: filters `kind` and `release` (a version); without `kind`,
  release cards are listed separately from issues, with their progress.
- `show_issue`: on a release card, its linked issues with their state and
  readiness, the progress, and what blocks publishing; on an issue, its
  release.
- No new tool; the issue tool count stays at five (D-7).
- The admin page's Issues tab shows release cards in a band above the lanes
  (D-8): version, state, owner, progress "n of m ready" and "n of m
  released", and its linked issues on request; each linked issue's card shows
  its release version; the board filters by release. The user creates,
  freezes, unfreezes, publishes and closes a release there under the same
  checks, recorded as `user`, never an approval of an agent action. All text
  is shown as text only.

## Acceptance criteria

Domain (pure; unit and property tests):

1. AC-1: A release is created only with a valid, unused version (a closed
   release's version too is used); an `issue` with a version, or a release
   without one, is refused naming the field.
2. AC-2: The release moves of the table succeed when their checks hold and
   are refused naming the missing item otherwise; `released` and `closed`
   are final.
3. AC-3: Freezing a release with no linked issue, or while another release
   of the project is frozen, is refused naming the reason.
4. AC-4: Linking to a frozen, released or closed release is refused; linking
   a closed issue, an issue in the release state, or a release card is
   refused.
5. AC-5: Unlinking from a frozen release without a note, or by a session
   that is not a release manager, is refused; with both it succeeds, and
   both histories carry the note.
6. AC-6: A linked issue cannot move into the release state on its own; an
   unlinked issue cannot while another release is frozen; with no frozen
   release it can (REQ-043's and REQ-048's tests pass unchanged).
7. AC-7: Publishing is refused, with nothing changed, when any linked issue
   is not ready or its guard into the release state fails; the refusal lists
   every such issue. Otherwise the card and every linked open issue move in
   one transaction, each issue with one history entry carrying the publish's
   result, evidence and commit; closed linked issues stay closed.
8. AC-8: Property test: for random projects of issues and releases and
   random sequences of moves and links, no issue enters the release state
   while a release it is not linked to is frozen, no issue linked to an
   unreleased release is in the release state, and at its publish a
   released release's linked issues are all in the release state or closed
   (afterwards each one is in the release state, closed, or counted as
   reopened).
8a. AC-8a: Moving an issue of a released release out of the release state
    succeeds, adds a "reopened" entry to the card's history, and the card's
    progress counts it as reopened, not released; the card stays
    `released`; linking the issue to a planning release then works, and
    while another release is frozen it cannot re-enter the release state on
    its own (rule 5).
9. AC-9: Closing a release clears the link of its open issues with one
   history entry each; its released issues keep the link.
10. AC-10: A session acting as `project-manager`, a session holding root and
    the user may create, freeze, unfreeze, publish and close; a session with
    another role, or one named for root that does not hold it, is refused
    naming the roles.

Storage and interfaces (daemon and MCP tests on `issues.db`):

11. AC-11: Kind, version and link survive a restart; an `issues.db` without
    them is migrated once, every existing issue becoming kind `issue` with
    no link and otherwise unchanged.
12. AC-12: A fault during publish or close leaves the card and every linked
    issue unchanged.
13. AC-13: The tools accept and report `kind`, `version` and `release` as
    in Interfaces; `list_issues` filters by kind and release; `show_issue`
    on a release lists its issues, progress and blockers; the tools still
    commit, push, publish and send nothing.
14. AC-14: A workflow without a release state refuses a freeze and a
    publish naming the missing mark; issues of such a workflow move as
    before.

Admin page (qa/ e2e, headless):

15. AC-15: The Issues tab shows each open release in the band above the
    lanes with its version, state and progress, updated within 5 seconds;
    a linked issue's card shows the version; filtering by release shows only
    its issues.
16. AC-16: The user creates, freezes, unfreezes, publishes and closes a
    release on the page; a refused move shows the refusal next to the card
    (no browser dialog); a version or title with markup is shown as text.

## Decisions (confirmed as recommended)

- D-1 A release is an issue of kind `release`. Recommend: it shares numbers,
  history, owner, search and the board with issues and needs no new store or
  tool. Alternative: a separate `releases` table and tools; rejected (more
  tools, a second history).
- D-2 The link lives on the member issue (`release`), like requirement ids
  (REQ-043): one release per issue, no list to keep in step. Alternative: a
  list on the release card; rejected (two sides to keep consistent).
- D-3 The release lifecycle is fixed, not part of the configurable workflow
  (REQ-048): its rules are the barrier itself; a user-edited release
  workflow could remove the barrier. The workflow only marks which issue
  state is the release state.
- D-4 Publish moves the linked issues together, in one transaction, using
  the publish's result, evidence and commit ("move together"); issues do not
  reach the release state one by one. The barrier is that every linked issue
  is ready, i.e. one move away from the release state (for the default
  workflow: in `qa`, or closed). Alternative: issues reach `released` one by
  one and the release waits until all have; rejected, because then an issue
  is marked released before its release is published. Trade-off: one
  evidence text covers every issue; per-issue QA evidence stays in their
  notes.
- D-5 Release managers are the `project-manager` role, root (held, not
  named), and the user. A fixed role name, as REQ-044 uses `requirements`.
  Alternative: a per-project setting of roles; deferred.
- D-6 At most one frozen release per project. Several can be in planning
  (the next release is prepared while the current one is frozen).
- D-7 No new tool: `kind`, `version` and `release` extend `create_issue`,
  `update_issue`, `list_issues`, `show_issue` and `move_issue`.
- D-8 The board shows releases in a band above the lanes, not as a lane: a
  release has its own states, which are not lanes of the workflow.
- D-10 Reopened after release (decided by requirements-1 on architect-1's
  question from developer-1's build, 2026-11-29): allowed and shown, not
  refused, because a shipped issue can need a fix and refusing would block
  real work; not silent, because the card would then claim a released issue
  that is not. Alternatives rejected: refusing moves out of the release
  state (blocks fixes); allowing with no card effect (the card lies).
- D-9 Unfreezing (frozen -> planning) is allowed with a reason, for a
  release that must take one more issue; the history records it.

## Trace

No test covers REQ-052 yet. Planned:

| AC | Test (to write, annotated `/* REQ-052: ... */`) |
|---|---|
| AC-1..AC-10 | `src/issues_tests.rs` or a new `src/issues/release_tests.rs` (unit + property) |
| AC-11..AC-14 | `src/issues/store_tests.rs`, `tests/issues.rs` (MCP) |
| AC-15..AC-16 | `qa/domains/` release domain, headless |
