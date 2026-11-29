# REQ-032 amendment A-1: a Codex message taken before it was seen (board #64)

Status: root's decision (2026-11-29) on architect-1's root cause; target the
0.6.4 hotfix. Register entries: [requirements.md](requirements.md) REQ-032
(Codex queue reading) and REQ-004 (honest delivery states). Step 2, a
receipt from the session's rollout, is a 0.8.0 card.

## Problem

A bridge message queued to a live Codex session stays `queued` for good when
Codex takes it within about a second: `src/daemon/wake.rs` `taken()` counts a
message as taken only when it was seen in Codex's queue before and is gone
now ("absence alone proves nothing"), and the 30-second sweep never saw it.

## Rules

- C-1 A bridge message becomes `delivered` (taken by the Codex session) when
  the bridge's own queue call for it succeeded and returned the queued
  item's id (`codex queue` prints "Queued message <id> for thread ...",
  `src/codex_wake.rs` `queued_submission`, kept with the message as REQ-046
  does), and a later successful read of that same Codex queue store
  (the same `queue_<n>.sqlite` of the same live thread) no longer holds that
  item, even if no earlier read ever saw it.
- C-2 It stays `queued` (never `delivered`) when the bridge removed or
  replaced the item itself (REQ-046 edit or delete), when the queue read
  failed or read another store than the one the item was added to, or when
  the bridge holds no item id for it (an older message). A session that
  ended meanwhile follows REQ-038.
- C-3 `delivered` for Codex means taken out of Codex's queue into the
  session, not read or answered; the admin page and the docs say so
  (REQ-004: honest states). The stronger proof, a receipt from the session's
  rollout, comes with step 2.
- C-4 The rule that a message once seen and then gone is taken (REQ-032)
  stays; C-1 adds the case of a message never seen.
- C-5 Never delivered without a receipt: the receipt is the queue call's
  item id together with that item's absence from a successful read of the
  same store; without both the message stays `queued`. Never resent: a
  message whose outcome the bridge cannot tell stays as it is, and an
  `uncertain` one is never resent automatically (CLAUDE.md, REQ-003).

## Acceptance criteria (`/* REQ-032: A-1 ... */`)

1. AC-1 (pure): `taken()` with the bridge's own queued item id returns the
   message when the item is absent from a successful read of the same store,
   with and without an earlier sighting.
2. AC-2 (pure): it does not return it when the bridge removed or replaced
   the item (REQ-046), when the read failed or came from another store, or
   without an item id.
3. AC-3: end to end with a fake Codex that takes an item within 100 ms of
   the bridge queueing it, the message becomes `delivered` by the next
   sweep, and the sender's receipt says so.
4. AC-4: the admin page's and README's description of `delivered` for Codex
   says "taken from the session's queue, not proof of reading".
5. AC-5: with the queue read failing, or the queue call's output carrying no
   item id, the message stays `queued` and is not queued again; an
   `uncertain` message is never resent by a sweep or a restart.

## Decisions (by the root session)

- D-1 The bridge's own successful queue call, with the item id it returned,
  is the evidence that the item was there; its later absence from the same
  store is then Codex taking it, not "absence alone".
- D-2 Cases the bridge caused or cannot read never count as taken.
- D-3 Step 2 (rollout receipt, else `uncertain`) is a 0.8.0 card.
- D-4 (from qa-3's #64 QA; architect-1 accepted it in review) An item
  queued before #64, with an id but no recorded store, counts as taken when
  Codex has exactly one queue store; with several stores it stays `queued`
  (C-5). This is what lets messages stuck before the fix turn `delivered`.
  Accepted risk: if Codex replaced its only store, an old item absent from
  the new one reads as taken; it affects only messages queued before #64,
  and new items always record their store.
