# REQ-049: Restart a session, requirements detail

Status: spec locked; D-1..D-7 confirmed by master as recommended (architect-1). Tracked as #13. Register entry:
[requirements.md](requirements.md) REQ-049. Changes REQ-028 (start and
close), REQ-038 (ended sessions), REQ-045 (model and effort), and refines
REQ-015's "no resume" rule.

## Problem

The user asked: "add a button to restart a session with the same arguments,
re-sending its prompt and keeping the last session id, but with new run
arguments or an edited prompt".

## What exists (source, 2026-11-28)

- A start (REQ-028) opens a terminal that runs only
  `session-bridge launch <token>`; the launch claims its directory, name,
  prompt and run arguments from the bridge (`Pending`, held 120 s,
  `src/daemon/spawning.rs`). Nothing of a start is kept after the claim
  except the name (`names.json`, by session id).
- Close (REQ-028) sends SIGTERM; it refuses a process that carries several
  sessions and a Codex app server.
- Claude Code 2.1.332: `--resume <session-id>` continues that conversation
  under the same id (`--fork-session` would give a new id).
- codex-cli 0.172.0: `codex resume [SESSION_ID] [PROMPT]` takes `--remote`,
  `-m`, `-c`, `-a`, `-s`, `--approve-for-me` and
  `--dangerously-bypass-approvals-and-sandbox`, but does not list `--yolo`.
- REQ-038: a local session that is not live has ended; its pending messages
  are refused.

## Scope (v1)

- A Restart action on the admin page for a local session the bridge started.
- A dialog prefilled with what the session was started with, all editable.
- The conversation continues under the same session id.

Out of scope v1: restarting sessions not started by the bridge, paired
laptops' sessions, the phone, agents restarting sessions (MCP, CLI),
restarting several sessions at once, changing a session's directory.

## Requirements by part

Launch record
- L-1 For every session the bridge starts, the bridge keeps a launch record
  from the moment the session is seen under its id: agent, role, model and
  effort with their sources (REQ-045), whether the user started it, the
  per-start extra flags, the directory, the name and the first prompt.
  Kept in the data folder (`launches.json`, owner-only, atomic), dropped 30
  days after the session was last seen.

The dialog
- D-a Prefilled from the launch record: role, agent (fixed: a restart keeps
  the agent), model, effort, extra flags, and the first prompt; "Send the
  first prompt again" unticked.
- D-b Model and effort follow REQ-045's checks; extra flags follow REQ-034's
  allowlist; the prompt follows the message rules; a role change assigns the
  new role and, when the prompt is re-sent, offers that role's instructions.
- D-c The preview shows the arguments the restart will run, as the spawn
  preview does.

The restart
- R-1 Admin page only; the control socket, MCP and a phone are refused.
- R-2 Allowed for a live local session with a launch record, in a process of
  its own that is not a Codex app server (as close, REQ-028). A session that
  holds root is refused before its launch record is looked at, so the answer
  is the same with or without one: "<name> holds root; the bridge does not
  close or restart it" (REQ-057, which replaces D-4).
- R-3 Everything is checked before anything happens (role, values, flags,
  prompt, the session still live under the process id the dialog showed: a
  stale one is refused, HTTP 409).
- R-4 Then the session is marked restarting, its process gets SIGTERM, and
  the bridge waits up to 10 s for it to exit. If it does not exit, the
  restart stops there: the session is still live, nothing else changed, and
  the page says so.
- R-5 A new terminal opens as for a start (REQ-028, same terminal setting,
  same directory, `session-bridge launch <token>`), resuming the same
  session: Claude `--resume <id>` with the same name (`-n`); Codex
  `codex resume <thread>` (with `--remote unix://` when the app server is
  there and the user's Run setting allows it, REQ-041). The first prompt is
  passed only when the user ticked it.
- R-6 Name and role assignment are kept (the role as the dialog chose it).
  The launch record is updated with the new values.
- R-7 Approvals: the user's Run tab choices (REQ-034) apply, as for a start
  by the user; for Codex, flags are spelled as `codex resume` accepts them
  (the bypass as `--dangerously-bypass-approvals-and-sandbox`).

Messages while restarting
- M-1 From R-4 until the session is seen again under its id, or 120 s at
  most, it counts as restarting, not ended: messages for it stay pending
  ("<name> is restarting") and are delivered once it is back; nothing is
  refused for having ended.
- M-2 If it is not seen again within 120 s, REQ-038 applies as for any ended
  session, and the page says the restart did not come back.
- M-3 Codex: the thread is the same, so its queued items (REQ-032) stay in
  its queue and run as Codex runs them.

Page
- P-1 A Restart button on a session (Projects tab session row, the
  conversation header), absent with the reason as a tooltip and text when R-2
  refuses. Without a launch record the reason says exactly that: "No launch
  record: this session was started before restarts existed, or not by the
  bridge, so its start arguments are not known." The other reasons: shares
  its process, runs in the Codex app server, on a paired laptop. A session
  that holds root has no Restart action; its row says that it holds root
  and is ended in its own terminal (REQ-057).
- P-2 While restarting, the session shows "restarting" (also in
  `list_sessions` status), then its normal status.

## Acceptance criteria

Pure (unit and property tests):

1. AC-1: The resume arguments: Claude gives `--resume <id> -n <name>` plus
   the run arguments and the prompt only when re-sent; Codex gives
   `resume <thread>` plus run arguments (resume spellings) and the prompt
   only when re-sent; no value is ever in a shell or AppleScript text
   (REQ-028's launch).
2. AC-2: Each R-2 refusal (holds root, no launch record, shared process,
   app server, paired laptop, not live) and each R-3 check (bad model,
   effort, flag, prompt, unknown role, stale process id) is refused with its
   reason before any process is signalled.
3. AC-3: The restarting window: messages for a restarting session are not
   refused as ended within 120 s; after 120 s without the session they are,
   as REQ-038 says (property test over random timings).

Daemon (tests with the stand-in terminal and agents):

4. AC-4: A restart of a started Claude stand-in: SIGTERM, a new launch with
   `--resume <same id>` and the same name; the session is listed again under
   the same id with its role; the launch record holds the new values.
5. AC-5: The same for a Codex stand-in with `codex resume <thread>`.
6. AC-6: With "send again" unticked no prompt is passed; ticked, the edited
   prompt is passed exactly.
7. AC-7: A message sent while restarting stays pending and is delivered once
   the session is back; a restart that does not come back in 120 s refuses
   it as ended.
8. AC-8: A process that does not exit within 10 s: the restart stops, no new
   terminal opens, the session stays live and unchanged.
9. AC-9: The control socket, MCP and a phone are refused (R-1).
10. AC-10: A session not started by the bridge, or started before launch
    records existed, offers no restart, shows the no-launch-record reason
    (P-1) and is refused with it.

Admin page (qa/ e2e, headless):

11. AC-11: The Restart dialog is prefilled from the launch record, validates
    like the start form, previews the arguments, and its confirm is in the
    page (no browser dialog).
12. AC-12: The session shows "restarting", then its normal status; a refused
    restart shows its reason.

## Decisions (confirmed as recommended)

- D-1 Which sessions. Recommend: only sessions the bridge started (a launch
  record), since only for them the bridge knows "the same arguments" and
  checked them (REQ-034's allowlist). Alternative: rebuild a command from
  the process's command line for other sessions; rejected, it would run
  unchecked flags from the user's shell.
- D-2 Same id. Recommend: always resume (Claude `--resume`, Codex `codex
  resume`), never fork: "keeping the last session id". REQ-015's "without
  `--resume`" is about delivering messages; a restart is a start the user
  asks for.
- D-3 First prompt. Recommend: not re-sent unless ticked (the conversation
  already has it); when ticked, the edited text is sent as a new message in
  the resumed conversation.
- D-4 Root. Replaced by REQ-057 (the user, 2026-11-29): the bridge never
  restarts a session that holds root. Before that: the user may restart a
  root session; root stays bound to its session id (unchanged by a resume).
  Agents never restart sessions.
- D-5 Messages. Recommend: a 120 s restarting window (the launch claim
  window) in which the session is away, not ended.
- D-6 A process that does not exit. Recommend: stop after 10 s without
  SIGKILL; the user can close it in its terminal. A forced kill could cut a
  write in the agent.
- D-7 Terminal. Recommend: a new window or tab as for a start; the old tab
  is left as the terminal leaves an exited process.

## Trace

No test covers REQ-049 yet. Planned:

| AC | Test (to write, annotated `/* REQ-049: ... */`) |
|---|---|
| AC-1..AC-3 | `src/spawn_tests.rs` (resume arguments), `src/daemon/restart_tests.rs` (checks, window) |
| AC-4..AC-10 | `tests/spawn.rs` with the stand-in terminal and agents |
| AC-11..AC-12 | `qa/domains/restart.ts`, headless |
