# Changelog

User-facing changes to session-bridge. Newest first. Each version lists
`### Changes` and then `### Fixes`.

## Unreleased

### Changes

### Fixes

## 0.8.11 - 2026-12-08

### Changes

- Support spawning and restarting console Antigravity CLI (`agy`) sessions with roles, model/effort defaults, and Run tab approval settings (defaulting to `--dangerously-skip-permissions` for bridge-started sessions, plus `--mode auto|accept-edits|plan` and `Ask`), and discover live CLI sessions from `~/.gemini/antigravity-cli`.

### Fixes

## 0.8.10 - 2026-12-08

### Changes

- Add native Antigravity session support (`antigravity:<uuid>`): discover live Antigravity sessions from `~/.gemini/antigravity/presence` and `conversation_summaries.db`, identify Antigravity callers in MCP and CLI (`ANTIGRAVITY_CONVERSATION_ID`, `conversationId` metadata, or ancestor PID), enable full issue/requirement/messaging/channel tools, deliver inbound messages via `agy` CLI when available, and register `session-bridge` in `~/.gemini/config/mcp_config.json` during `session-bridge install`.

### Fixes

## 0.8.9 - 2026-12-03

### Changes

### Fixes

## 0.8.8 - 2026-12-03

### Changes

### Fixes

- Wait for macOS service removal before reporting that stop or uninstall succeeded.

## 0.8.7 - 2026-12-03

### Changes

### Fixes

- Show Codex messages as delivered only after their exact input has a native receipt; show unresolved handovers as uncertain.

## 0.8.6 - 2026-12-03

### Changes

### Fixes

- Retry or close a Codex session that did not return after a restart while its pending messages wait safely.

## 0.8.5 - 2026-12-02

### Changes

### Fixes

- Keep the bridge responsive to other requests while it discovers an unknown
  session, and retain native replies while a slow discovery finishes.

## 0.8.4 - 2026-12-02

### Changes

- Publish macOS-only patch releases for faster delivery; Windows and Linux
  verification and binaries are reserved for X.Y.0 release cuts such as 0.9.0.

### Fixes

- Match channel mentions and default recipients using Unicode case folding,
  including mixed-case session names with spaces and non-ASCII role names.
- Show refused and uncertain delivery reasons below chat messages, so they can
  be read without hovering over the status badge.

## 0.8.3 - 2026-12-02

### Changes

### Fixes

- Apply saved approval choices to root-started workers and remote Codex
  launches and restarts, so selected unattended sessions do not stop for prompts.
  Restarts retain the validated settings; incomplete native-default resets are
  refused before the existing client stops.
- Keep a newly started caller's session snapshot intact during its first
  control request, and reject remembered sessions that are no longer live.

## 0.8.2 - 2026-12-02

### Changes

- Prefer a compatible installed agterm app for new macOS terminal settings,
  and start sessions through its background control API. Saved terminal choices
  remain available in Run.

### Fixes

## 0.8.1 - 2026-12-02

### Changes

### Fixes

- Start and restart managed sessions in a new Terminal tab when a window is
  already open. Both Terminal and iTerm create a window only when none is open.

## 0.8.0 - 2026-12-01

### Changes

- Codex enables live web search by default. For sessions you start or restart
  from the admin page, the approval default is now Never with the configured
  sandbox. Explicit Run choices take precedence, including On request imported
  from a Codex shell alias. Agent and command-line starts keep their native
  approvals.

- Launched sessions proceed with already-authorized work without another
  procedural confirmation. The built-in root prompt drops routine resource
  preflights and session-maintenance requirements; native Run settings stay
  under your existing choices.

- Never kill root: the bridge no longer closes or restarts the session that
  holds root, from the admin page, `session-bridge close`, or another session's
  `close_session`; each says "<name> holds root; the bridge does not close or
  restart it". The Projects tab and the conversation header show no Close or
  Restart for it, `list_sessions` marks it with `holds_root`, and the bridge's
  instructions tell agents never to end its process. To end it, give the
  session another role first, or close it in its own terminal.
- Use one current assignee and release per issue. Phase roles and the active
  release control execution; future-release assignments remain queued without
  occupying WIP, while upgrades retain assignment history and a recovery copy.
  Unresolved historical names remain readable and unassigned during upgrades.
  Assigned clarification work counts toward the active work limit, including
  when an issue is created; explicit non-WIP queues remain exempt.
  Admin and phone sends retain client replay IDs alongside strict issue inputs.
  Review independence follows the current verified developer attempt while
  preserving earlier authorship and unresolved legacy evidence. Retrying failed
  work retains the authors of other passed steps for independent review.

- Configure project teamwork workflows with a user-run skill helper, and offer
  default pipeline roles on a new installation.

- Filter the issue board and list by release and current assignee, with the
  selected filters restored when you reopen the view. Choose a live session
  by name and role when moving an issue to its next phase.

- Configure project delivery workflows with editable SVG blocks and persisted
  issue playbooks. Independent checks keep moving after a failure; handoffs go
  only to the assigned agent, with revision-bound evidence and restart recovery.
  Automatic recovery notices identify the bridge as their author, not the user,
  and appear in the correct project channel without a filesystem path label;
  the notification identity cannot be used as a caller to read channels or list sessions.

### Fixes

- Keep Issues List titles readable beside an open issue, with horizontal scrolling for the remaining columns and a detail pane that leaves room for the list on narrower windows.
- A Codex session the bridge starts on your Codex app server, by you or by
  an agent, carries the name the start returned and acts in its role, root
  included, from its first request. Two starts in one folder get their own
  names and roles. Closing or restarting it ends only its own terminal
  client, never the shared app server or other sessions. If the app server
  cannot create the session's conversation, the start fails with the reason
  in its window.
- Starting a session on macOS no longer brings Terminal or iTerm2 to the
  front: the new window or tab opens while you keep working where you were,
  and in iTerm2 the tab you were looking at stays selected. One exception:
  when iTerm2 has no window open, iTerm2 opens in front.

## 0.7.0 - 2026-11-30

### Changes

- Issues tab List: switch the Issues tab between Board and List. The List
  holds every issue, closed and released ones included, with its number,
  title, state, owner, reviewer, QA owner, requirements, release and last
  change. Search it as `list_issues` searches, narrow it by state, owner
  and requirement, sort each column but Requirements both ways, and page
  through it 100 rows at a time; the page address keeps the view, search, filters and sort. A
  row opens its issue, and the link under the board opens the finished
  issues in the List, newest first.
- Requirements show their issue numbers: `REQ-051 #6 #12` on the
  Requirements tab, in `list_requirements` and `show_requirement`, in the
  trace report (a `label` column beside the id in md and csv) and in the
  export (`issues: #6, #12`). The id alone stays the requirement's id; a
  label given as an id is refused with the id to give.
- `create_requirement` and the tab's create form link a new requirement to
  issues in the same call (`issues`); an unknown issue creates nothing.
- The Issues and Requirements tabs keep what they show in the page address
  (project, filters and the open issue or requirement), so a reload or a
  shared link opens the same view and Back and Forward step through views.
  An issue number on Requirements opens that issue beside its board, a
  requirement id on an issue opens that requirement, and the panel's Back
  returns to where you came from; an issue or requirement that does not
  exist says so. The issue's detail is now a side panel next to the board
  instead of a dialog over it.
- A message refused because its session ended now names the live session
  of the same project that holds that name, if any ("A live session has
  that name now: <id>."), so the sender knows whom to address; nothing is
  resent.
- Kickoff team table from your template: when
  `~/.session-bridge/report-templates/team-snapshot.md` is valid, the
  table follows it, with each session's name, role, agent, state and the
  issue it works on; the bridge's own snapshot line stays first, and a
  missing or invalid file gives the usual table.
- Sessions can read their project's channel with the new `read_channel`
  tool: its posts, every message between its sessions, and your direct
  messages to them with their answers, with delivery states, newest last,
  paged and filtered by kind or session; read only, and marked as agent
  input, never your approval.
- Images in messages: attach up to 4 PNG, JPEG, GIF or WebP images to a
  message or channel post on the admin page or a phone allowed to send as
  you. The bridge stores a re-encoded copy without metadata and adds a line
  per image naming the file, which the agent opens with its own tools;
  chats show thumbnails. Images are deleted with their message and after
  30 days, and can all be deleted at once.
- Release cards: a release is an issue of kind `release` with a version
  that issues link to. Freeze it and no other issue reaches the release
  state, and no new issue joins it; publish it (result pass, evidence and
  the commit) and every linked issue moves into the release state
  together, or nothing moves and each unready issue is named. Release
  managers are project-manager sessions and the root session: they create
  one with `create_issue` (`kind`, `version`), link issues with `release`,
  and filter `list_issues` by release. Projects without release cards work
  as before.
- Issue workflows: a state can require who an issue is assigned to (owner,
  reviewer or QA owner, a live session acting in one of the roles you
  list). A move into it, by a session or by you, is refused naming the
  state, field and reason until that is so, and while an issue is there
  the field cannot be cleared or given to a session the rule does not
  accept. The default workflow has no such rules; `show_issue` and the
  board list each move's rules. A workflow can also mark the state that
  releases put issues into; the default marks `released`.
- The root role replaces the master preset: a new bridge no longer offers
  `master` (an existing `master` role stays yours, unchanged), and the
  built-in root instructions now carry the coordination text. A project's
  coordinator is the session you choose, else the session that holds root,
  shown as "root session" on the Projects tab and in started sessions'
  first prompt. A channel post without a mention goes to the root session
  when the channel has no default recipient.
- Every session shows what it works on: `list_sessions` gives each
  session's current issue from the project's board (`working_on`: number,
  title, state, the field naming it, how many others it holds, and the
  project goal) or `no_issue` when a working session holds none (root and
  project-manager sessions are exempt). A session works on one issue at a
  time: a change that would give it a second issue it is responsible for
  now (owner in in-progress or fix, reviewer in review, QA owner in qa),
  by a session or by you on the board, is refused naming the issue it
  already holds. A workflow state can be marked `wip: false` so issues
  parked there do not count. A project can have a goal of up to 200
  characters, set through the admin page's API (`user_set_project_goal`;
  the page has no goal field yet); sessions see it in `list_sessions`, and
  a session the bridge starts gets it, labelled, in its first prompt.

### Fixes

- A locked issues or requirements database is reported after 5 seconds on
  a slow or busy machine too, instead of after up to 10 seconds, when a
  call could already have given up waiting for its answer.
- On the Requirements tab, the keyboard focus stays on its requirement when
  the list refreshes (a new trace, a change made elsewhere) instead of
  falling back to the page.

## 0.6.5 - 2026-11-29

### Fixes

- Sessions started while the laptop is busy are listed and reachable
  again: when Codex's process checks are slow or fail, the bridge keeps
  listing the Claude sessions it reads and the Codex sessions it found
  last, instead of keeping the whole list unchanged.
- The Phones tab says when a phone keeps refusing this laptop's
  certificate, and how to fix it.

## 0.6.4 - 2026-11-29

### Fixes

- Mentions reach sessions whose names contain spaces: `@My Session` in a
  channel post (on the admin page or a phone) now reaches the session named
  "My Session" instead of being read as `@My`. The longest matching name
  wins, and an unknown name is refused as before.
  Clicking a mention chip after typing the start of such a name, such as
  `@My Se`, completes it.
- A message to a Codex session now shows delivered once Codex takes it,
  also when it took it within seconds (before, most stayed `queued`).
- Removing a waiting message from a Codex session no longer risks it
  showing as delivered: it shows as removed by you.

## 0.6.3 - 2026-11-29

### Fixes

- Sessions started from the bridge open reliably in iTerm2: the start
  command no longer races the new tab's shell startup (which could fail
  with "command not found"); it runs in your login shell, so your PATH
  applies. If your shell's startup files ask a question (an update prompt,
  say), answer it in the new tab. Terminal waits for the shell before
  starting the session.

## 0.6.2 - 2026-11-29

### Changes

- Restart button on the admin page for a session the bridge started: it
  resumes the same conversation under the same session id, with the role,
  model, effort, flags and first prompt you choose (the prompt is re-sent
  only when you tick it); messages wait while it restarts. Start arguments
  are kept in `launches.json` for 30 days.
- Requirements export and import: `session-bridge requirements export`
  prints the project's requirements as a Markdown register, or writes it
  with `--out` for a baseline in git; `requirements import <file>` moves a
  register into a project that has none. The README now has a Requirements
  section.
- Requirements trace: `session-bridge trace` reports which tests and code
  name each requirement and the gaps (untested, unannotated tests, unknown
  or deprecated ids, missing parents, requirements no issue names, a stale
  committed register), with `--check` for CI and `--register` to run
  without the bridge; the Requirements tab shows the summary and filters by
  gap; agents use `trace_requirements`.

### Fixes

- The phone app sends messages again in No certificate mode: a send failed
  there before, because the app used a browser function that exists only
  over HTTPS.
- Two sessions started one right after the other no longer get the same
  name: a start that has opened but is not yet listed keeps its name.
- Tables in chat messages fit their bubble: long cells wrap instead of
  stretching the table sideways, the header stays on one line, and short
  columns such as `#` stay narrow; on the phone, long words in table cells
  wrap too.
- A Claude session whose session record has stray bytes after its JSON
  (left by a shorter rewrite) is listed again and can use the bridge's
  tools; before, it was ignored and its `send_message` failed with "Cannot
  identify caller". The bridge logs such a record once and never changes it.

## 0.6.1 - 2026-11-29

### Changes

- Issues tab: each card shows its owner, reviewer and QA owner as chips
  that say whether the session is live, waiting for your answer or ended;
  a live one's chip opens its chat. An Owner filter under the project
  picker narrows the board.
- Edit and delete your unread messages on the admin page: messages the
  bridge still holds, and messages still in a live Codex session's queue
  (taken out through your Codex app server). Opening an edit pauses the
  message (new delivery state `paused`, kept across restarts, never sent
  while you edit); saving sends the new text under the same message id;
  deleting marks it "removed by the user". Messages that may already be read
  say why they cannot change. Downgrade note: an older bridge cannot start
  on a history that holds a `paused` message; finish or cancel edits first.
- Requirements: sessions with the requirements (or root) role create and
  update the project's requirements through four MCP tools and link them
  to issues; any session of the project lists and reads them; the admin
  page has a Requirements tab.
- A root session may now start sessions while its project has fewer than 16
  live sessions (was 8).
- Issues: each project's moves follow its workflow, kept in its
  `issues.db`; without one, today's states, moves and checks apply. A
  workflow lists states, the moves between them and what each move needs
  (a result, evidence, a commit, criteria, an owner, a mover other than
  the owner, or one of some roles). Only the admin page checks and saves
  one; a save that removes a state with issues says how many and moves
  them where you choose. `show_issue` and the board list each issue's
  moves with what they need. A bridge with issues upgrades `issues.db`
  once on its first start; the issues stay as they were.

### Fixes

- A command or session tool used while the bridge is still starting no
  longer fails with "Message read timeout" or starts a second service: it
  waits for the bridge, up to 30 seconds, and then says "The bridge is
  still starting after 30 s; inspect daemon.stderr.log". A restarted
  service is also waited for up to 30 seconds (was 5). A bridge whose
  first look for sessions fails under load now starts anyway and finds
  them on its next pass, and keeps your queued messages meanwhile.

## 0.6.0 - 2026-11-28

### Changes

- Phone access without a certificate: a new bridge offers a "No
  certificate" mode (plain HTTP on port 47822, pairing by QR code with both
  sides proving the code, every request and reply encrypted and signed per
  session). In this mode a phone reads but edits no roles or schedules, and
  sends as you only after you allow it for that phone; signing in from a new
  address shows a notification. Upgraded bridges stay in certificate mode
  until you switch on the Peers tab; switching unpairs every phone.
- Sessions you or a root agent start are told to run long jobs (builds,
  test suites, watches, servers) in the background by default, so your
  messages are never stuck behind a command.
- Roles: the preset master role no longer names "four Terra coding agents";
  it coordinates the coding agents of the project. An existing master role
  is yours and keeps its text.
- Roles: the built-in root role now says to close sessions that have no
  current task and start them again when work needs them.
- Issues: sessions track their project's work as issues from defined to
  released with five new tools (`create_issue`, `update_issue`,
  `move_issue`, `list_issues` with ranked search, `show_issue`); moves are
  checked (criteria and owner, review and QA results, evidence, the
  commit), every change is kept in the issue's history, and the admin
  page's Issues tab shows the board and lets you move cards. Issues are
  kept per project in `~/.session-bridge/<project-id>/issues.db`.

- Roles: a role can carry start defaults (an agent, and per agent a model
  and an effort) on the Roles tab. Starting a session with the role uses
  them unless you choose otherwise in the New session form, on the Projects
  tab, with `session-bridge spawn ... --model <m> --effort <e>` or in
  `spawn_session`; the forms show the defaults and the exact command, and
  the start result names the model and effort used and where each came from.

### Fixes

- The admin page's sidebar keeps each conversation to two neat lines:
  long names no longer wrap but end with "..." (the full name shows on
  hover), and the text is smaller and even.

## 0.5.1 - 2026-11-28

### Changes

- Sessions waiting for you (a permission prompt, a question, a plan
  approval, a Codex approval or input request) show what they wait for in
  `list_sessions`, on the admin page, on the phone and on a paired laptop. A
  session sending to one is told that its message is queued and is read
  after you answer, so it does not resend.

### Fixes

- Picking a mention chip after typing "@" or the start of a name completes
  that mention instead of adding a second one ("@ @lead").
- The phone's chat list previews a message as plain text, without Markdown
  marks such as `**` or backticks.
- Chats on the admin page and the phone keep messages sent within the same
  second in the order they were sent, on every refresh; the phone shows a
  channel post once, with each recipient's state, instead of once per
  recipient.
- Phone access: the iPhone install steps, on the install page and on the
  admin page, now start with removing older session-bridge phone app
  profiles. They carry a certificate of the same name, which could be
  trusted instead of the current one.

## 0.5.0 - 2026-11-28

### Changes

- Roles: the preset **master** role adds "Staying responsive": it runs long
  work in the background or delegates it, takes the recommended decision
  instead of asking you, discusses open choices with the architect or
  researcher, and never asks you: an action that needs your consent is
  reported as a proposal instead. New installs get it; an existing master
  role is kept, so copy the section into it on the Roles tab if you want it.
- Roles: a third preset role, **reviewer**, reviews each change before it is
  committed and reports ranked findings to the coordinator and the author.
  It is offered once, also on upgrade; a role of yours named reviewer is kept.
- Admin page: the Run tab's "Run on my Codex app server" choice (on by
  default) lets you start Codex sessions as plain `codex`, without
  `--remote unix://`; the bridge then cannot start your messages in them.
  Sessions an agent starts still run on the app server.
- Admin page: the Cron, Peers, Run and Roles tabs show what each pane is for,
  confirm an assigned role where you assigned it, read a cron line as you type
  it, and show the networking state next to its switch.
- Admin page: tidier and more accessible: consistent buttons and fields, tabs
  that scroll on narrow windows and work with arrow keys, tables that scroll
  instead of squeezing, readable dark-mode badges, and a search box on the
  Projects tab.
- A session that has ended (closed, exited, or gone from its laptop) leaves
  the admin page's Chats: its direct chat and its agent conversations are no
  longer listed, and a project's channel shows only while a session is live
  there. Messages still waiting for an ended session are refused ("<name> has
  ended; not delivered") instead of waiting forever, and are not delivered if
  the session id comes back.
- The bridge keeps its config and message history in `~/.session-bridge`: the
  config as JSON files, the history as `history.jsonl`. On the first start it
  copies your config (roles, schedules, run settings, pairings, your user
  address) from `~/.local/state/session-bridge`; no message is carried over,
  not even one still waiting, so Chats starts with an empty history. The old
  folder is kept as it was. The socket and logs stay where they were. A bridge
  run with `SESSION_BRIDGE_STATE` also starts its history empty. The history
  is compacted on start, and a history line that cannot be read stops the
  start with its line number instead of resending a message. Going back to
  an older release may send the messages still waiting in the old folder.
- The Projects tab remembers projects: a project stays listed after its last
  session ends, so you can start a new session there. Folders that no longer
  exist and temporary folders are left out.
- Star projects on the Projects tab to keep them at the top. The tab lists
  starred projects first, then projects with live sessions, then the rest by
  name; phones show the stars but cannot change them.

### Fixes

- Phone access: an iPhone whose default browser is Chrome could not install
  the bridge's certificate, since iOS installs profiles only from Safari.
  The certificate QR code now opens a page that installs it in Safari, or
  shows the link to copy into Safari, and the admin page can download the
  profile for AirDrop. Once trusted, the phone app works in Chrome too.
- Channel composer: roles are offered apart from sessions, labelled and
  coloured as roles, so `@architect` no longer looks like a session that does
  not exist. A mention nobody matches now says "No session or role holder
  named @name in #project".

## 0.4.6 - 2026-11-27

### Changes

- Roles are Markdown files in the bridge's roles folder: edit them in any
  editor and the bridge picks up the change within a few seconds. The Roles
  tab shows each role's file, opens the folder, lists files it could not
  load and why, and refuses a save that would overwrite an edit made in
  another editor. Your roles move to the folder on the first start.

### Fixes

- A phone that had tried to sign in too often could stay locked out for
  minutes, its retries using up the allowance again. It now waits the time
  the bridge asks for and then signs in.

## 0.4.5 - 2026-11-27

### Fixes

- The Projects tab stopped updating (sessions that ended stayed listed, new
  ones did not appear) after you picked an agent or role in a project's
  start form, until you clicked elsewhere. It now stays current and keeps
  what you entered in the form.
- Phone pairing used the Mac's .local name, which phones often cannot
  resolve; it now uses the Mac's IP on the local network. Install the new
  certificate profile on the phone once: it stays trusted when the Mac's
  address changes.
- Edit in the table of all schedules (Cron) or all roles (Roles) did nothing
  visible: the filled form stayed hidden. It now opens the form, as choosing
  the item in the sidebar does; saving or cancelling returns to the list.
- On the Run tab, typing before the saved settings had loaded kept the
  form's defaults, and Save then wrote them over your settings. The form now
  waits for your settings before it takes input.
- The Run tab's command preview showed `--remote unix://` for Codex on a Mac
  where the Codex app server is not running; it now shows the command a
  session started now would run.

## 0.4.4 - 2026-11-26

### Changes

- **Phone access**: turn it on in the admin page to read and send chat and
  channel messages and edit schedules and roles from a phone on the same
  network. The phone trusts the bridge's certificate once and pairs with a
  one-time code that you confirm on the laptop. macOS and Linux only for now.

## 0.4.3 - 2026-11-26

### Changes

- A **Run** tab sets how the sessions you start from the admin page run: the
  terminal app, and for Claude and Codex an approvals choice (from Ask to
  Bypass all) and extra flags, which you can fill from your zsh `claude` and
  `codex` aliases. Sessions started by a root agent or from the command line
  always ask for approval. The flags that keep a session connected to the
  bridge cannot be removed; extra flags are limited to known ones.
- Remove a message that still waits for a session (in the bridge, or in a
  Codex session's own queue) from the session's waiting list.
- Starting a session takes your own instructions for it, added to its first
  prompt after the role's.
- Started sessions do not stop on interactive questions: Claude's question
  dialog is off, and both agents send decisions to the project's master you
  chose, or else to you in the project's channel.
- Chat shortcuts: **Kickoff** and **Rebalance** (in a session's chat and in a
  channel) ask for status or a rebalance of the team's work and attach the
  team table; **Send role** sends a session its role's instructions again.
- Every admin tab uses the whole window, with a sidebar of its items and a
  main pane, like the chat.

### Fixes

- A message to a Codex session stayed `queued` in the history after the
  session had taken it (Codex sends no read receipt). The bridge now marks it
  `delivered` once it has left the session's queue.
- After the bridge was updated, Codex sessions' session-bridge tools failed
  ("disconnected"): each session keeps its MCP server from when it started,
  and that older server could not read the newer bridge's replies. The MCP
  server now passes replies through as they are, so it keeps working across
  updates. Sessions started before this version need one restart.

## 0.4.2 - 2026-11-26

### Changes

- On macOS a started session opens in iTerm2 when it is installed, as a new
  tab in its front window (a window when none is open), unless you chose
  Terminal in the form.
- Two roles come with the bridge: **master** (coordinates the other sessions
  and kicks off the work) and **researcher** (finds risks and blockers on the
  critical path). Assign them, or start a session with them, like any role;
  your own roles are kept.
- Chat shortcuts: **Kickoff** now also works in channels, and a new
  **Rebalance** button asks for the work to be rebalanced across the team and
  a new assignment table; both messages carry the team table. **Send role**
  sends a session its role instructions again, after you confirm.

### Fixes

- The bridge could stop responding when the machine was busy: it looked for
  sessions (a scan of every open file with `lsof`) inside its message loop,
  every 3 seconds and again on every send. Session discovery now runs on its
  own, and the costly Codex scan runs only when Codex's processes or lock
  files change (at least every 30 seconds), so messages, the admin page and
  the session tools stay responsive and the bridge uses far less CPU.
- A Claude or Codex session started from the admin page asked to log in
  again: when the bridge had started the terminal app itself, that app
  inherited the bridge's `CLAUDE_CONFIG_DIR`, which makes Claude use another
  configuration. Started sessions no longer get it. Quit and reopen a
  terminal app the bridge started to clear it for your own windows.

## 0.4.1 - 2026-11-26

### Changes

- A Codex session busy in one long turn no longer leaves your messages
  waiting: after 2 minutes the bridge hands your queued message to the
  running turn, as if you typed it during that turn, and takes it out of
  Codex's queue. Only your own messages, each once.
- Scheduled messages that piled up in a busy Codex session's queue are
  collapsed: older copies of the same scheduled message are removed from
  Codex's queue, and only the newest runs. Messages you typed stay.

## 0.4.0 - 2026-11-26

### Changes

- Start a Claude or Codex session with a role from a channel's **New
  session** button or `session-bridge spawn`: it opens in a Terminal or
  iTerm2 window (macOS), a `cmd` window (Windows) or off screen in tmux,
  screen or `script` (Linux), named `{short}-{role}-{n}`, with the role's
  instructions as its first prompt and its normal approval prompts.
- Close a session on this laptop from its conversation or with
  `session-bridge close`.
- The built-in **root** role: a root session gets the MCP tools
  `spawn_session` and `close_session` to start and close non-root sessions
  in its own project.
- A **Kickoff** button in a session's conversation fills in a request for
  its issue status and queued work in priority order.
- A **Projects** tab: this laptop's projects with their sessions and master;
  start a session with a role in a project or close one there. A project's
  master is your choice, else the session named or holding `master`, else
  `lead`, else the first by name.
- The chat sidebar groups by project and sorts by name by default.
- The admin page shows the bridge's version in its header, and wide tables in
  messages (such as the kickoff's team table) scroll sideways instead of
  wrapping.
- A session shows how many messages wait unread for it (not handed over
  yet, or still in Codex's own queue), lists them in its header, and warns
  with the count before you send another.
- The menu-bar icon's Install service and Uninstall service items moved into
  a **Background service** submenu, away from a stray click.
- The admin page's Peers tab shows CPU, memory and disk usage of this laptop
  and each paired laptop, and the CPU and memory of each local session's
  process (a shared Codex app server is shown as shared).
- A Codex session that was interrupted no longer leaves your messages
  waiting in its queue: the bridge asks your Codex app server to start your
  queued message, as if you typed in that session (only your own messages,
  only for sessions open on this laptop; their approval prompts stay).
- A scheduled message is not sent again while its previous post to a
  session is still unread: that session is skipped, the run says so, and the
  Cron tab shows each schedule's last run.
- Kickoffs carry a team table generated by the bridge: every session of the
  project with its role, agent, host, state, CPU and memory, and when it
  last sent or got a message. Turn it on per schedule with **Attach the team
  table**; it is already on for saved schedules whose message says "kick
  off". The Kickoff button adds it to the next message.

### Fixes

- Running `session-bridge network on` while networking was already on could
  leave the bridge reporting networking on but no longer listening, so
  paired laptops went offline. The old listener is now closed before the new
  one starts, and an unchanged `network on` keeps the running one.
- A laptop paired by address, without network discovery or an SSH tunnel
  (for example over a VPN or with `--local-only`), showed as "paired,
  offline" although it answered. It now shows online while it answered any
  request in the last minute.

## 0.3.0 - 2026-11-26

### Changes

- README: a feature overview with screenshots and a 45-second demo video,
  recorded from `demo/`: three simulated machines in Docker (two laptops on
  one network, one remote host reached by SSH) with scripted stand-in agents.
- Remote hosts over SSH: `session-bridge remote add <ssh-host>` keeps an SSH
  tunnel (your keys or agent) to a bridge running with `network on
  --local-only` on that host; pair it with its one-time code and its sessions
  appear like a paired laptop's. Also on the admin page's Peers tab.
- Admin page tabs: Chats, Cron, Peers and Roles. Roles are named instructions
  you assign to sessions: assigning sends the instructions once, the session
  shows a role badge, and `@role` in a channel reaches every holder. Every
  session shows its peer as a badge; the sidebar groups by peer or project,
  filters by peer and sorts by activity or name. New icon: a box with Wi-Fi
  waves, in the menu bar and on the page.
- Admin page (`session-bridge admin`) as a chat, like Slack: a channel per
  project and a direct conversation per session (this laptop and paired
  laptops), plus read-only conversations between agents. Message text is
  formatted from Markdown. A message you send reaches the session as your
  words and never counts as approval; answers appear on the page.
- Channels: `@channel` reaches every session of the project and `@name` one
  session; a channel can have a default recipient (for example your lead
  session) for posts without a mention. The sidebar groups channels and
  sessions by project, and conversations between agents by who started them.
- Scheduled messages: the admin page adds, edits, runs and deletes channel
  posts on a cron schedule (for example every 10 minutes to `@master` in
  `#mono`), each as one marked line in your crontab; your other crontab lines
  are shown read-only and left unchanged. Not on Windows.
- macOS menu-bar icon for the bridge started at login: status, Open admin,
  Install/Uninstall service, Check for updates / Update, and Shut down with
  confirmation. It appears after reinstalling (`session-bridge install`).
- Releases carry prebuilt binaries for macOS (Apple silicon, Intel) and
  Windows with SHA256SUMS. New `session-bridge update [--check]` installs the
  latest release after checking its checksum and restarts the service.
- Run the bridge without the background service: `session-bridge daemon`
  from a shell (macOS and Windows), `SESSION_BRIDGE_STATE=<absolute dir>` for
  a separate one, `session-bridge stop`, and `session-bridge uninstall`
  (removes only the background service). `install` refuses to replace a
  service registered for another home.
- After upgrading, restart running Claude Code and Codex sessions so their
  MCP server can read the new `user:` addresses.

### Fixes

- Session listing no longer fails now and then with "Codex metadata query
  failed: unable to open database file": when Codex has checkpointed its
  database (no -wal file), the bridge reads it as an immutable snapshot.

## 0.2.0 - 2026-11-26

### Changes

- Several laptops: `session-bridge network on` announces the bridge on the
  local network (Zeroconf), `session-bridge discover` lists the bridges found,
  and `session-bridge pair <host>` pairs two laptops with a one-time code shown
  on the chosen laptop. Sessions on paired laptops appear in `list_sessions`
  with a `host` and can be messaged; the new delivery state `forwarded` means
  the other laptop's bridge saved the message. Networking is off by default.
- `session-bridge admin` opens a local setup page for networking, pairing and
  recent deliveries.
- Windows: the service, CLI, MCP server, and durable store now run on Windows.
  `session-bridge.exe install` registers a per-user logon task named
  `session-bridge` that starts the service at logon and restarts it after a
  failure, without elevation. Discovering live sessions and delivering into
  them is not available on Windows yet.
- macOS: the LaunchAgent label is now `com.aileron-tech.session-bridge`.
  Reinstalling retires an agent registered as `fr.aileron.session-bridge`;
  state, executable path, and MCP entries are unchanged.
- Added a command reference to the README and a usage reference for agents to
  `AGENTS.md`.

## 0.1.0 - 2026-11-24

### Changes

- First public release: MCP tools `list_sessions` and `send_message` for
  existing Codex and Claude Code sessions on macOS.
- Listing and sending default to the caller's exact project directory; an
  explicit `project` enables cross-project coordination.
- Codex delivery through the native `codex queue`; Claude delivery through its
  native inbox. Claude's `/list-agents` and `SendMessage` see parent Codex
  sessions.
- Pending messages survive service restarts; a message whose delivery is
  uncertain is never resent automatically.
- `session-bridge install` sets up the executable, LaunchAgent, and MCP entries.
