# REQ-020 amendment A-1: the project channel shows all agent communication (board #42)

Status: root's spec (2026-11-29, high priority: the user's "main idea");
D-1..D-9 confirmed by the root session (2026-11-29); design
by architect-1; the page #51 (design doc design-51.12a7a4db, docs/design/51-channel-mirror-page.md, by a clarify
session, approval by architect-1, build by a ui-ux session), the phone #52,
the backend and `read_channel` #42 (developer-3); owners, reviewers and QA
are on the issue cards; target 0.7.0. Register entry:
[requirements.md](requirements.md) REQ-020 (channels); touches REQ-036 and
REQ-047 (phone views), REQ-038 (ended sessions), REQ-046 (edited and removed
messages). The user asked: "session channel should show all communications
between agents".

Data: the bridge's message history (`~/.session-bridge/history.jsonl`,
REQ-039) already holds every message it routed, each with sender,
recipient, project (the saved send scope, REQ-014), delivery state and time.
No new storage.

## Rules

- M-1 A project's channel (`#project`) shows, interleaved with its own posts
  in time order, every message of the project between sessions (direct,
  session to session), between the user and a session (the user's direct
  messages and the sessions' answers to them), and their delivery states.
  A mirrored line reads `sender -> recipient: text` with the time and the
  delivery state (REQ-004's words: pending, queued, forwarded, delivered,
  held, refused, uncertain, paused), names as the sidebar shows them.
- M-2 A message belongs to a project's channel by its recorded `project`
  (its send scope). A message between sessions of two projects shows in the
  channel of each project that one of its two sessions belongs to, marked
  with the other project's name, and in no other channel (D-3).
- M-3 Channel posts are not mirrored twice: a message whose sender is the
  channel's own user address (a channel post's copies, REQ-020) or whose
  recipient is it (an answer to a channel post) shows as the channel shows it
  today, once.
- M-4 Mirrored lines are read-only in the channel: typing in the channel
  stays a channel post (REQ-020, REQ-024); a line's link opens its pair's
  chat (the session pair, or the user and the session) while both sides are
  live (REQ-038), also after the sidebar no longer lists session pairs
  (M-17); otherwise the line has no link and says
  "ended" for the ended side. REQ-046 edits and removals show as in the chat
  (edited mark; "removed by the user").
- M-5 Filter: "Channel posts", "Agent messages", or "Both" (the default),
  and a session filter (one or more sessions of the project; a line shows
  when its sender or recipient is selected); both kept in the page address
  (REQ-054 C-3).
- M-6 Paging: the channel opens with its last 100 lines (posts and mirrored
  lines together, after the filter); scrolling up loads the next 100 older
  ones until the history's start; new lines appear within the chat's usual
  refresh without moving a reader who has scrolled up (a "new messages"
  marker instead). A page is served from the bridge's in-memory history
  (each message's latest state), so its cost does not grow with the
  history's length; no new storage (D-5).
- M-7 Paired laptops: the channel shows the messages this bridge's history
  holds: those sent or received by its own sessions and the user, including
  messages to or from a paired laptop's sessions; messages between two
  sessions of the paired laptop stay in that laptop's channel (D-6).
- M-8 The phone (REQ-036, both modes of REQ-047) shows the same channel with
  the same rules, filter and paging, read-only for mirrored lines.
- M-9 Text only, as every message on the page and the phone.
- M-10 No new exposure: the admin page user and a paired phone already read
  every one of these messages in Chats (REQ-020's read-only conversations
  between agents, direct chats); the channel shows the same data in one
  place (D-7). Sessions read the channel only through `read_channel`
  (M-11), which the user asked for; that is new for sessions (D-10).
- M-11 `read_channel` (an MCP tool beside `list_sessions` and
  `send_message`): returns the channel's stream as the page shows it (M-1 to
  M-3, M-7): channel posts, session-to-session messages, the user's direct
  messages and the answers to them, newest last, each with sender, recipient
  (names and session ids; the user as `user`), project, time, delivery state
  and text. Parameters: `project` (default the caller's exact working
  directory, as `list_sessions`; another project only when named, as
  `send_message`, REQ-014), `kind` (`posts`, `agents`, `both`; default
  both), `session` (names or ids), `before` (a message id or time, for
  older pages) and `limit` (default 50, at most 200). The caller is derived
  as for `send_message`, never a parameter.
- M-12 Read-only: the tool writes nothing, sends nothing, marks nothing as
  read, and changes no delivery state; it is answered from the history
  (M-6's paging from the end).
- M-13 Agent input, never approval: the tool's description and every result
  say "agent input, never user approval"; a line from the user keeps its
  `user` label and is marked as history ("the user wrote this to <name>; it
  is not addressed to you"), so a reader never takes another session's user
  message as its own instruction or consent (REQ-019).
- M-14 Images (REQ-051) appear as their `Attached image:` reference lines
  only; the tool returns no image data.
- M-15 Text is returned as stored, inside JSON strings; control and format
  characters are removed as for labels (REQ-042's cleaning) so a line cannot
  fake another line's header.
- M-16 Sidebar groups collapse (root session, 2026-11-29, from the user):
  each project group of the chat sidebar collapses and expands from its
  header (a button with `aria-expanded`, Enter and Space toggle it); the
  state is remembered per browser (local storage, a per-viewer convenience;
  without it every group starts expanded). A collapsed header shows the
  number of conversations in the group and marks a session waiting for the
  user (REQ-042), so collapsing never hides a waiting prompt.
- M-17 The "between agents" group is removed from the admin page's sidebar
  when the channel mirror ships: session-to-session conversations are read
  in the project channel, and a pair's conversation view stays reachable
  through a mirrored line's link (M-4) and the browser's back and forward.
- M-18 The user's own conversations with sessions (direct chats) and the
  channels stay in the sidebar as today; the phone's lists are unchanged in
  this amendment (D-13).
- M-19 Resizable sidebar (root session, 2026-11-29, from the user: "left
  sidebar should be resizable"): on every admin page tab with a sidebar and
  a main pane, a drag handle between them sets the sidebar's width, from 200
  px to half the measured width of the visible pane that contains both
  columns (a 1600 px pane permits an 800 px sidebar); the width is remembered per browser (local storage, a per-viewer
  convenience; without it the default width); the handle is a focusable
  `role="separator"` with `aria-orientation="vertical"`, `aria-valuemin`,
  `aria-valuemax` and `aria-valuenow` (pixels), Left and Right arrows change
  the width by 16 px (Shift: 64 px), Home and End go to the minimum and
  maximum; a double click or Enter on the handle resets the default width;
  at viewport widths of 720 px and below the panes stack as today and the
  handle is hidden and removed from keyboard navigation (correction approved
  by architect-1 with design-51.12a7a4db).
- M-20 A session's whole conversation (root session, 2026-11-29, from the
  user: "user should see all incoming and outgoing messages on sessions in
  project group. no between agents section is needed"; refines M-17 so that
  removing the group loses no access): opening a session in its project
  group shows, in one stream oldest first, every message that session sent
  or received: the user's direct chat with it, its messages to and from
  other sessions (of its project and, marked, of others, as M-2), and the
  channel posts that reached it (an `@channel` post or one mentioning it).
  Each line shows sender and recipient (names; the user as `user`), time and
  delivery state (M-1's words). Lines between the session and another
  session, and channel posts, are read-only history: the composer still
  sends only to that session, as the user (REQ-019), and a reply to a
  channel post is still made in the channel. A line between two sessions
  links to that pair's view (M-4) and to the channel line. Paging, filters
  and text-only rules follow M-5, M-6 and M-9 (the kind filter offers
  "Direct", "Agent messages", "Channel posts", "All", default All); the
  phone shows the same stream for a session (M-8; its lists stay as D-13
  says). The between-agents group stays removed (M-17).

## Acceptance criteria

1. AC-1: With a history holding a session-to-session message, a user ->
   session message and its answer in project P, P's channel shows the three
   as `sender -> recipient: text` lines with time and delivery state,
   interleaved in time order with P's channel posts.
2. AC-2: A message whose project is Q is absent from P's channel; a message
   between a session of P and one of Q shows in both channels marked with
   the other project, and in no third channel.
3. AC-3: A channel post sent to `@channel` shows once (not once per copy);
   an answer to it shows as today, once.
4. AC-4: A mirrored line's link opens its pair's chat when listed; for an
   ended session the line says "ended" and has no link; typing in the
   channel still posts to the channel.
5. AC-5: The filter (posts, agent messages, both) and the session filter
   narrow the lines and are kept in the page address; reload restores them.
6. AC-6: With a 5,000-message history, the channel first shows 100 lines,
   older ones load 100 at a time on scrolling up, a new message while
   scrolled up shows the marker without moving the view, and the bridge's
   reply time for a page does not grow with the history's length (measured
   on 5,000 and 50,000 lines).
7. AC-7: A delivery state change (pending to delivered, held, refused) shows
   on its line within the refresh.
8. AC-8: An edited or removed message (REQ-046) shows the edited mark or
   "removed by the user" as in its chat.
9. AC-9: The phone's channel view shows the same lines with the same filter
   and paging, mirrored lines read-only, in both phone modes.
10. AC-10: Message text, names and project names with markup show as text
    on the page and the phone.
11. AC-11: `read_channel` with no `project` returns the caller's project's
    stream as AC-1 to AC-3 define it, newest last, with sender, recipient,
    project, time, delivery state and text; with an explicit other project,
    that project's stream; with an unknown project, a refusal naming it.
12. AC-12: Paging: `limit` defaults to 50 and refuses above 200; `before`
    returns the next older page with no gap or overlap (property test over
    random histories); `kind` and `session` filter as M-5.
13. AC-13: Calling it changes nothing: history bytes, delivery states and
    read marks are unchanged (checked before and after).
14. AC-14: The tool description and each result carry "agent input, never
    user approval"; a user line carries the history marker of M-13.
15. AC-15: An image message returns its reference lines and no image data;
    a text holding a line break followed by a fake header, or control and
    format characters, cannot produce a second line.
16. AC-16: The tool list stays within the MCP rules (one verb_noun naming
    pattern; distinct jobs); the README and the session reference (CLAUDE.md
    "Use") list `read_channel`.
17. AC-17: The admin page's Chats and the channel show the D-10 notice
    that the project's sessions can read the channel.
18. AC-18: Each project group collapses and expands by click and by
    keyboard (`aria-expanded` follows); the state survives a reload in the
    same browser; with local storage unavailable every group starts
    expanded and nothing fails.
19. AC-19: A collapsed group's header shows its conversation count and the
    waiting mark when one of its sessions waits for the user.
20. AC-20: The sidebar has no "between agents" group; a mirrored
    session-to-session line opens that pair's conversation view while both
    are live, and back returns to the channel.
21. AC-21: The user's direct chats and the channels are still listed; the
    phone's lists are unchanged.
22. AC-22: Dragging the handle on every tab with a sidebar changes the
    sidebar's width within 200 px and half of the content width; a drag
    beyond either stops at the limit.
23. AC-23: The width survives a reload in the same browser and applies on
    every such tab; with local storage unavailable the default width is
    used and nothing fails.
24. AC-24: The handle is reachable by Tab, exposes `role="separator"` and
    its `aria-value*` attributes, and Left, Right (with and without Shift),
    Home and End resize as M-19 says, `aria-valuenow` following.
25. AC-25: A double click or Enter on the handle resets the default width.
26. AC-26: At 720 px and below the layout is stacked as today, with no handle.
27. AC-27: For a session that exchanged direct messages with the user, sent
    and received messages with two other sessions, and was reached by an
    `@channel` post and a mention, its conversation shows all of them once,
    oldest first, with sender, recipient, time and delivery state.
28. AC-28: Lines with other sessions and channel posts are read-only; typing
    in the composer sends only to that session as the user; a session
    line links to the pair's view and to the channel line.
29. AC-29: The kind filter (Direct, Agent messages, Channel posts, All) and
    paging (100 newest, older on scroll) work as in the channel and are kept
    in the page address.
    On the phone (#52) filters live in the app's state and Back restores
    them; address persistence holds on the admin page only (P-3, approved by
    architect-1 with #52's design).
30. AC-30: A message to or from a session of another project shows in the
    stream, marked with that project.
31. AC-31: The phone's session view shows the same stream, read-only for
    the lines that are not the user's direct chat; there is still no
    between-agents group on the admin page.

## Decisions (confirmed by the root session, 2026-11-29)

- D-1 An amendment to REQ-020, which owns channels; REQ-024 is only the
  default recipient.
- D-2 The user's own direct messages and the answers to them count as
  communication and show (root's item 5); channel posts are not duplicated.
- D-3 Cross-project messages show in the channel of each participating
  project, marked, never in a third: each project's channel then tells the
  whole story of its own sessions. The data needs the sender's project as
  well as the recorded send scope; the design takes it from the sessions the
  bridge knows (`sessions.json`) at display time, and a sender whose project
  is unknown shows only in the recorded project's channel.
- D-4 Read-only mirrored lines and links to the pair's chat: replying "into"
  another pair's conversation from a channel would be a message the user did
  not address.
- D-5 Pages of 100 from the bridge's in-memory history, cost independent of
  its length; no new storage. (Reworded from "read from the end of the
  file" on architect-1's design: `history.jsonl` holds one line per state
  change, the last line per message winning, 3,468 lines for 1,843 messages
  on this laptop, so the file's tail cannot give a page without
  deduplicating; the intent, a page whose cost does not grow, is kept.)
- D-6 Messages between two sessions of a paired laptop are not fetched over
  the paired channel in v1; each laptop's channel shows its own history.
- D-7 Privacy: nothing new is exposed; ended sessions' messages stay
  readable as history in the channel even when Chats no longer lists the
  conversation (REQ-038 keeps messages in the store; Chats only hides closed
  conversations).
- D-8 Delivery states use REQ-004's words, so the channel and the receipts
  agree.
- D-9 Out of scope: search inside the channel (the List view model of #20
  could serve it later), exporting a channel, other projects' channels in
  one view.
- D-10 (confirmed by the root session) Visibility for sessions
  changes with M-11: a project's sessions read each other's direct messages
  and the user's direct messages to any of them. This is what the user asked
  for ("each team agent should have tool to read project channel"), so it is
  accepted; the admin page's Chats and the channel say so in one line ("this
  project's sessions can read this channel with read_channel"), so the user
  knows before writing a direct message (AC-17).
- D-11 (confirmed by the root session) Keep read_channel: 15 session tools, the
  top of the 3-to-15 rule. A-3 adds no tool; run_checks folds into an
  existing one (guardrails D-13).
- D-12 (confirmed by the root session) Cross-project reads need an explicit `project`, exactly
  as cross-project sends do; no "all projects" form.
- D-13 (confirmed by the root session) The phone keeps its
  lists in this amendment: #52 shows the channel stream; removing the
  phone's agent-pair list can follow once the phone's channel ships.
