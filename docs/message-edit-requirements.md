# REQ-046: Edit and delete the user's unread messages, requirements detail

Status: spec locked; D-1..D-6 confirmed by master. The commit that ships
`paused` also updates README, CLAUDE.md's delivery-state list and
CHANGELOG.md. Tracked as #8. Register entry:
[requirements.md](requirements.md) REQ-046. Extends REQ-035 (remove a waiting
message); relies on REQ-003, REQ-032, REQ-038.

## Problem

REQ-035 lets the user remove a waiting bridge message from the session header
list. The user wants Slack-like edit and delete on their own messages in the
chat window, with sending paused while they edit.

## What the agents allow (source, 2026-11-28)

- Bridge-held messages (`pending`, `held`): the bridge owns them, so it can
  change or withdraw them (`src/waiting.rs` `removable`).
- Codex, on the user's app server: `thread/queue/delete` (used since REQ-035,
  `src/codex_wake.rs` `queue_delete`), and an experimental
  `thread/queue/update` (`vendor/codex/codex-rs/app-server-protocol/src/protocol/v2/thread.rs:1003`,
  replaces a queued item's input). Codex's queue file is read only, never
  changed (REQ-032).
- Claude: a message handed to Claude's native inbox is `queued`; Claude has
  no call to take it back and sends no receipt (REQ-025), so the bridge cannot
  tell whether it was read.
- Paired laptop: once `forwarded`, the other bridge owns delivery (REQ-017).

## Per state

| State | Delete | Edit | What the page says when not possible |
|---|---|---|---|
| `pending`, `held` | yes | yes (pauses) | - |
| `paused` (new) | yes | yes (already paused) | - |
| `queued`, Codex item still in its queue (app server) | yes (REQ-035) | yes: taken out with `thread/queue/delete`, then paused | "already read" when Codex took it first |
| `queued`, Codex without app server | no | no | "in Codex's queue; start the app server to change it" |
| `queued`, Claude | no | no | "in Claude's inbox; Claude cannot take it back" |
| `dispatching` | no | no | "being handed over" |
| `forwarded` | no | no | "on <host>; change it there" |
| `delivered`, `refused`, `uncertain` | no | no | "delivered" / "not delivered" / "delivery uncertain; check the session" |

## Flow

1. Open edit: the message becomes `paused` (for Codex: deleted from Codex's
   queue first; on failure nothing changes and the edit is refused).
2. Save: new text in place, marked edited, previous text kept in the store;
   back to `pending` under the same message id; delivered as a new hand-over
   (Codex: at the end of its queue).
3. Cancel: back to `pending` with the old text.
4. Delete (from any editable state, including paused): `refused` with
   "removed by the user"; final.
5. A paused message stays paused, across restarts, until save, cancel or
   delete, or until its session ends (REQ-038 refuses it).

## Acceptance criteria

State rules (pure; unit and property tests):

1. AC-1: `editable(state, location)` and `deletable(state, location)` match
   the table for every delivery state and location (exhaustive match, no
   catch-all).
2. AC-2: Property: no sequence of edit, save, cancel, delete and restart takes
   a message from `uncertain`, `delivered` or `refused` to another state, or
   sends a `paused` message.
3. AC-3: `paused` survives a daemon restart and is not dispatched or
   retried; `recover_delivery` leaves it paused.

Bridge-held (daemon tests):

4. AC-4: Editing a `pending` message pauses it; saving delivers the new text
   once with the same message id; the old text is in the store, not in the
   delivered text.
5. AC-5: Cancelling an edit delivers the original text once.
6. AC-6: Deleting a `pending`, `held` or `paused` message marks it `refused`
   ("removed by the user"); a later restart or reconnect of the recipient
   never delivers it.

Codex (tests against a fake app server, as `tests/codex_wake.rs`):

7. AC-7: Editing a message still in a Codex queue calls `thread/queue/delete`
   for its item, then pauses it; saving queues the new text once, with the
   message id line kept, so REQ-032 matching still works.
8. AC-8: When `thread/queue/delete` fails because the item was taken, the
   edit is refused with "already read" and the message is not paused or
   resent.
9. AC-9: Without the app server a queued Codex message offers neither edit
   nor delete.

Not changeable (daemon tests, admin e2e):

10. AC-10: A Claude `queued`, a `dispatching`, a `forwarded`, a `delivered`, a
    `refused` and an `uncertain` message each refuse edit and delete, and the
    page shows the reason from the table instead of the action.

Who and where:

11. AC-11: Only the admin page edits or deletes; the control socket, MCP and
    a phone are refused; a message whose sender is not a user address is
    refused.
12. AC-12: A save, cancel or delete with a stale version (the state or text
    changed since shown) is refused (HTTP 409) and nothing changes.

Channels and schedules:

13. AC-13: Editing a channel post sent to three sessions, one already
    delivered, changes the two others and lists the delivered copy with its
    state.
14. AC-14: A scheduled post (REQ-025) waiting in the bridge can be edited and
    deleted; the schedule itself is unchanged; an edited post still counts as
    the schedule's previous post for REQ-025's no-stacking rule.

Page (qa/ e2e, headless):

15. AC-15: Each of the user's messages that can change offers Edit and Delete;
    an edited message shows "edited"; a deleted one shows "removed by you";
    a paused one shows "paused while you edit" and the waiting counts
    (REQ-032) include it.
16. AC-16: Delete asks for confirmation on the page (no browser dialog).

## Decisions (confirmed as recommended)

- D-1 A new delivery state `paused`, not `held` with a reason: `held` means
  waiting for the recipient's approval (README, CLAUDE.md), and a reader of
  the state should not have to parse reasons. Adds a user-visible state:
  README, CLAUDE.md delivery list and changelog are updated with it.
- D-2 Codex edit retracts (delete, then queue the new text) instead of
  `thread/queue/update` in place: it pauses as the user asked, uses the
  stable delete call already in use, and avoids an experimental API. Cost:
  the edited message moves to the end of the Codex queue.
- D-3 No automatic resume: a paused message waits for the user. Sending a
  text the user was in the middle of changing would be wrong; the waiting
  counts show it.
- D-4 Deleted and previous texts stay in the store (REQ-038: messages stay)
  and are not shown; there is no edit history view in v1.
- D-5 Forwarded messages cannot be changed in v1; editing across paired
  laptops needs a new peer request and is v2.
- D-6 Same message id after an edit, so receipts, REQ-032 matching and
  `client_id` repeats (REQ-036) refer to one message.

## Trace

No test covers REQ-046 yet. Planned:

| AC | Test (to write, annotated `/* REQ-046: ... */`) |
|---|---|
| AC-1..AC-3 | unit + property tests next to `src/waiting.rs` and `src/domain.rs` |
| AC-4..AC-6, AC-10..AC-14 | `tests/admin_messaging.rs`, `tests/messaging.rs` |
| AC-7..AC-9 | `tests/codex_wake.rs` with a fake app server |
| AC-15..AC-16 | `qa/domains/chats.ts`, headless |
