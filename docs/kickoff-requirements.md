# REQ-031 amendment A-1: the team snapshot from a template (board #21)

Status: master's spec (2026-11-29); D-1..D-3 confirmed by master, D-4..D-6
recommended; design by architect-1; build by developer-2 after #6.
Register entry: [requirements.md](requirements.md) REQ-031 (the kickoff's
team table). Code: `src/team.rs` `attach` (pure) and
`src/daemon/kickoff.rs` `with_team` (reads the data and calls it).

## Problem

The kickoff's team table (REQ-031) has a fixed layout built into
`src/team.rs`. The sessions' own reports now follow templates in
`~/.session-bridge/report-templates/` (README.md with the rules), and the
team snapshot there (`team-snapshot.md`) has a different layout. The user
wants the bridge's snapshot to follow that template, falling back to the
built-in layout when the file is missing or invalid.

## Rules

- R-1 At send time, the bridge reads
  `~/.session-bridge/report-templates/team-snapshot.md` (the config folder,
  REQ-039). A change applies to the next kickoff, with no restart.
- R-2 The bridge's provenance line ("Bridge-generated team snapshot (session
  data, not the user's words), #<project> at send time:") and the separator
  before it are always written by the bridge, before the template's output;
  a template cannot remove or change them (D-1).
- R-3 Placeholders the bridge fills (D-2), written `{name}`:
  - in any part: `{project}`, `{live}` (number of live sessions), `{waiting}`
    (number waiting for the user), `{goal}` (the project goal, REQ-043 A-2
    W-10, `-` when unset);
  - in the row line: `{session}` (name without the project prefix), `{role}`,
    `{agent}`, `{host}`, `{state}` (`busy`, `idle`, or `waiting for you:
    <label>`, REQ-042), `{usage}`, `{last}` (`sent 5m ago`, never the text),
    `{release_goal}` (its current issue's release goal, or `-`),
    `{working_on}` (the session's current issue as REQ-043 A-2
    derives it, as `#N <title>`, `-` when none; D-3).
- R-4 The row line is the first table row of the template, after the
  header and separator rows, whose placeholders are all row placeholders; it
  is repeated once per session, in today's order. The header and separator
  rows are kept as written.
- R-5 A part of the template (a block between blank lines; a bold label
  and the list right under it are one part) outside the row table that holds
  any placeholder other than `{project}`, `{live}` and `{waiting}` is left
  out, a row placeholder such as `{session}` included (it has no value
  outside a row), as the
  templates' README asks ("drop the parts that have nothing to say"); text
  without placeholders is copied as written.
- R-6 Values are filled in one pass and escaped as cells are today (one
  line, `|` escaped, the same length limits, `-` when empty); a value is
  never read as a placeholder, and other Markdown in it is written as typed,
  inside its cell.
- R-7 Invalid template, so the built-in layout is used: the file is missing,
  unreadable, not UTF-8, larger than 16 KiB, has no row line, or its row line
  holds a placeholder that is not a row placeholder, or a `{` without its
  `}`. The bridge logs the reason once per file content (not per kickoff);
  the kickoff is sent either way.
- R-8 REQ-031's limits stay: the message with its snapshot stays within the
  message size limit; rows that do not fit are left out and counted; no
  message text of any session is shown.

## Acceptance criteria (`/* REQ-031: A-1 ... */`)

1. AC-1: With a valid template, the snapshot is the provenance line, then
   the template with its placeholders filled, the row line once per session
   in today's order.
2. AC-2: A template that tries to remove or reword the provenance line
   still gets the bridge's line first.
3. AC-3: Every row and part placeholder of R-3 is filled with the session's
   data; `{working_on}` equals the session's `working_on` in `list_sessions`
   (REQ-043 A-2), or `-`.
4. AC-4: A part holding an unknown placeholder is left out; a part without
   placeholders is copied; the row table's header is kept.
5. AC-5: A session name or role holding `|` or a line break is escaped as
   the built-in table's cells are (`|` as `\|`, line breaks joined to one
   line) and stays inside its cell; one holding `{role}` is not expanded;
   other Markdown (`**x**`, `[a](b)`) is written as typed, not escaped
   (R-6; decided by the root session from qa-3's #21 QA).
6. AC-6: Each invalid case of R-7 gives the built-in layout, unchanged from
   today, and one log line naming the reason; a second kickoff with the same
   file logs nothing new.
7. AC-7: The size limit holds with a template: rows that do not fit are left
   out and counted; a template whose fixed text alone exceeds the limit
   falls back to the built-in layout.
8. AC-8: Editing the file changes the next kickoff without a restart.

Tests: AC-1..AC-7 pure in `src/team_tests.rs` (the template text passed in);
AC-6's log and AC-8 in a daemon test with a fake config folder.

## Decisions (D-1..D-3 confirmed; D-4..D-6 recommended)

- D-1 The provenance line stays the bridge's: it is the boundary that keeps
  session-chosen names from being read as the user's words (REQ-031); a
  template is configuration, not a way around it.
- D-2 A fixed, documented placeholder set. The templates are written for
  people with free-text prompts (`{One sentence: ...}`, `{claude or codex}`,
  `#{n} {short title}`); the bridge cannot fill those. The README gains a
  section listing the bridge's placeholders, and `team-snapshot.md`'s row
  should use them: `| {session} | {role} | {agent} | {working_on} | {state} |`.
  The master changed the file so (2026-11-29); the README lists R-3.
- D-3 `{working_on}` comes from the issues store (REQ-043 A-2's one
  derivation: owner, reviewer or QA owner by session name): it is the only template column the built-in table lacks and the
  bridge can fill truthfully. "Waiting for you" details and the "Next" ETA
  table cannot be derived and are left out (R-5).
- D-4 Only `team-snapshot.md` is rendered by the bridge; the other templates
  stay for sessions' own reports.
- D-5 Paired laptops' sessions fill the same placeholders (`{usage}` empty,
  `{working_on}` from this laptop's issues for that name).
- D-6 Out of scope: templates per project, other kickoff parts, the phone.
