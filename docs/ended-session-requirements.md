# REQ-038 amendment A-1: name the live successor in an ended-session refusal (board #25)

Status: master's spec (2026-11-29); D-1..D-3 confirmed by master as
recommended; build by developer-2 after #6. Register entry:
[requirements.md](requirements.md) REQ-038. Code: `src/domain.rs`
`to_ended_session` (pure), called from `src/daemon.rs` (a pending message
and a send to an ended session).

## Problem

A session restarted or replaced under the same name gets a new session id.
A message to the old id is refused "<name> has ended; not delivered", and the
sender cannot tell that a live session now holds that name, so it does not
know whom to address instead.

## Rules

- R-1 When the bridge refuses a message because its local recipient has
  ended (REQ-038), and live local sessions in the message's project (its
  saved send scope, REQ-014) other than the recipient hold the recipient's
  name, the reason adds: "A live session has that name now: <session id>."
  (several: "Live sessions have that name now: <id>, <id>.", in id order,
  at most 3, then "and <n> more"). Otherwise the reason is unchanged.
- R-2 Only the text changes: the message stays `refused`, is never
  delivered, redirected or resent, and the successor receives nothing
  (REQ-038, CLAUDE.md: never resend automatically).
- R-3 The successor is determined once, at the refusal, from the
  discovery the refusal uses; the reason is not updated afterwards.
- R-4 A recipient without a name of its own (its name is its id) never has
  a successor.
- R-5 A paired laptop's bridge applies the same rule to its own sessions in
  the refusal it reports back (REQ-038).

## Acceptance criteria (`/* REQ-038: A-1 ... */`)

1. AC-1: Pure: `to_ended_session` with no successor gives exactly today's
   text; with one, the text with "A live session has that name now: <id>.";
   with four, three ids in order and "and 1 more".
2. AC-2: End to end: a pending message for an ended Claude session, whose
   name a new live session of the same project holds, is refused with the
   new session's id in the reason; the new session receives nothing.
3. AC-3: A live session with that name in another project is not named.
4. AC-4: A send to an ended session (not only a pending retry) gets the same
   reason.
5. AC-5: The reason shows unchanged in the receipt, `list_sessions`'
   receipts, `session-bridge status` and the admin page's chat (as text).

## Decisions (confirmed as recommended)

- D-1 Same project only, as the send scope (REQ-014): naming a session in
  another project would invite cross-project sends nobody intended.
- D-2 The session id, not the name, is given: the name is the same and says
  nothing; the id is what `send_message` takes.
- D-3 The text gives information, not an instruction: it does not say
  "resend"; whether to write to the successor is the sender's own decision.
