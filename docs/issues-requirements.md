# REQ-043: Issues (SDLC tracking), requirements detail

Status: spec locked; decisions D-1..D-8 confirmed by master (D-3 storage
and BM25 search decided by the user: per project SQLite with FTS5, see
Storage and Search). Tracked as #5. Register entry:
[requirements.md](requirements.md) REQ-043. Implemented in baadfe0: store,
rules, MCP tools, search and the admin page's issue calls (board, card,
move). The Issues tab page (AC-18..AC-25 on the page, and the page side of
AC-9c and AC-19) is implemented by ui-ux-1's tab patch, with qa-1's QA run
33/33 passing.

## Problem

The project manager tracks work by hand in channel posts: issue state, owner,
next step, blockers and review/QA results are scattered across messages and
lost on compaction. The user asked for a module to manage issues along the
SDLC, tools for the project-manager role, and a kanban board tab on the admin
page.

## Scope (v1)

- One issue store per project: `<data folder>/<project-id>/issues.db` (SQLite).
- Ranked search (FTS5, BM25) for agents finding issues by context.
- MCP tools for sessions on this laptop, own project only.
- An Issues tab on the admin page: read the board, open a card, move a card.

Out of scope v1: paired laptops' issues, phone, cross-project issues, a CLI
command, external trackers, creating or editing issues on the admin page,
parent issues, recorded decisions, notifications, reminders and timers,
drag-and-drop.

## Storage

Per project in the data folder: `<data folder>/<project-id>/issues.db` and
`project.json` (the folder). Requirements (REQ-044) use the same folder
(`requirements.db`).

Project id: `<slug>-<hash16>`.

- hash16: the first 16 lowercase hex digits of the SHA-256 of the project
  folder's UTF-8 bytes, the folder spelled one way as REQ-040 spells a star
  (absolute, no repeated or trailing separators, no `.` parts, `..`
  refused; symbolic links not resolved, as REQ-014 matches folders).
- slug: the folder's last component lowercased, every character outside
  `a-z` and `0-9` turned into `-`, runs collapsed, `-` trimmed, cut to 32
  characters, `project` when empty; for people only, never parsed. So the
  same folder always gets the same id, and two folders of the same name get
  different ids.
- Each id folder holds `project.json` (`{"folder": "<folder>"}`, written
  atomically and owner-only before the first issue). When it names another
  folder, every issue and requirement call for the folder is refused with
  "project id collision: <id> belongs to <other folder>" and nothing is
  written.
- A moved or renamed folder is a new project with a new id and starts empty
  (#1 again). The old id folder is never changed, deleted or merged; the
  Issues tab lists it read-only as "<name> (folder missing: <old folder>)"
  while that folder does not exist, and a folder recreated at the old path
  gets its issues back.

- SQLite with FTS5, built into the bridge on macOS, Windows and Linux; never
  the system `sqlite3` program (Windows has none).
- Owner-only: the folder 0700; the database and its journal files
  (`-wal`, `-shm`, `-journal`) 0600.
- One transaction per change (create, edit, move): the issue row, one
  appended history row and the search index change together or not at all.
  A change is durable when its call answers (synchronous writes).
- History rows are append-only: no call changes or removes one.
- Numbers: the next number is allocated inside the change's transaction and
  is unique per project.
- Schema version in `user_version`. An older schema is migrated in one
  transaction on first open; a newer one refuses the project's calls with
  "issues.db schema <n> is newer than this bridge" and writes nothing.
- Unreadable: a database that cannot be opened or fails its integrity check
  on first open refuses that project's calls with "issues.db: <error>"; it is
  never rewritten, replaced or deleted; the bridge and other projects run on.
- Locked: when another program holds the lock for more than 5 seconds, the
  change is refused with "issues.db is locked; nothing was changed". The
  outcome is certain (nothing written), and nothing is retried automatically.

## Search

`list_issues` takes `query` (and `limit`, default 20, at most 100):

- Ranked by FTS5 `bm25()`, best first; equal ranks by number.
- Indexed: title, acceptance criteria, next step, blocker, requirement ids,
  and the notes and evidence of the history.
- Each match carries a snippet: up to 16 words around the match, matched
  words between `[` and `]`.
- The other filters (state, owner, blocked, include_closed) apply as without
  a query.
- The query is words only: split into runs of letters and digits; each word
  is quoted as an FTS5 string; words are joined with OR. Quotes, `*`, `-`,
  `^`, `:`, parentheses and the keywords AND, OR, NOT, NEAR are searched as
  text and never change the query. More than 500 characters or 32 words, or
  no word, is refused.
- The index is changed in the change's transaction, so a change is found as
  soon as its call answers.

## Data

| Field | Rule |
|---|---|
| number | `#N`, per project folder, from 1, max+1, never reused (issues are never deleted) |
| title | 1..200 characters after trim |
| acceptance criteria | list, 0..20 items, each 1..500 characters |
| state | `defined`, `in-progress`, `review`, `fix`, `qa`, `released`, `closed` |
| owner, reviewer, QA owner | session name or empty; set only to a live session of the project; kept by name after it ends |
| next step | 0..500 characters |
| blocker | text 0..500 characters, and/or `waits_for` = an existing issue number in the same project, not itself |
| requirements | 0..20 ids of the form `REQ-` + 3 or more digits, no duplicates; form only, not checked against a register |
| priority | integer, default = number; board order is priority, then number |
| history | append-only list of changes: who, when (unix seconds), kind (create, edit, move), from, to, result, note, evidence, commit |

Text fields: tabs and line breaks allowed in note, evidence and criteria only;
other control and format characters are refused (not silently removed), so the
history is what the sender wrote. Note and evidence 0..4000 characters.
A value out of range is refused naming the field and the limit.

Link to requirements (#6, REQ-044): stored only on the issue. A requirement's
issues are read from the issues that name it. #6 does not change this contract.

## States and exit checks

```
defined -> in-progress -> review -> qa -> released
                          review <-> fix
                          qa -> fix, released -> fix
any state except closed -> closed (final)
```

| Move | Needs (besides a non-empty note) |
|---|---|
| defined -> in-progress | at least one acceptance criterion; an owner |
| in-progress -> review | (note says what is ready: commit or diff) |
| review -> qa | result PASS; evidence; sender is not the owner |
| review -> fix | result NOT PASS (findings in the note) |
| fix -> review | - |
| qa -> released | result PASS; evidence (tests run, counts, harness); commit |
| qa -> fix, released -> fix | result NOT PASS |
| * -> closed | reason (the note) |

`released` records that the change shipped; recording it commits, pushes and
publishes nothing. A blocker never blocks a move; it is a mark.

## Acceptance criteria

Store and rules (pure; unit and property tests):

1. AC-1: Creating two issues in project A and one in project B gives A #1, #2
   and B #1; closing A #2 and creating another gives A #3.
2. AC-2: Each move in the allowed table succeeds when its check is met; every
   other (from, to) pair is refused with an error naming the move, and the
   issue is unchanged (property test over all pairs and random sequences:
   the state is always one of the seven, closed never changes).
3. AC-3: Each exit check, when unmet, refuses the move with an error naming the
   missing item (`acceptance criteria`, `owner`, `result PASS`, `evidence`,
   `commit`, `reason`, `reviewer must not be the owner`).
4. AC-4: Every successful create, edit and move appends exactly one history
   entry with who, when, from, to, result, note, evidence, commit; a refused
   one appends none.
5. AC-5: Each field limit in the Data table refuses the first value outside it
   and names the field.
6. AC-6: `waits_for` naming a missing issue, another project's issue or the
   issue itself is refused; the blocker mark is on while the waited-for issue
   is neither released nor closed, and off after.

Persistence (integration tests on a daemon with its own state dir):

7. AC-7: Issues and history created before a daemon restart are listed
   unchanged after it, and the next number continues.
8. AC-8: The store is `<data folder>/<project-id>/issues.db` (data folder
   `~/.session-bridge`, or the `SESSION_BRIDGE_STATE` folder); the folder is
   0700, the database and its journal files 0600; nothing is written under the
   project folder; the id folder holds `project.json` with the folder as
   REQ-040 spells it.
9. AC-9: Storage failures, each leaving the database unchanged:
   - a change interrupted inside its transaction (fault injected before
     commit) leaves no issue row, history row or index entry of it;
   - a database with a newer `user_version` refuses every call of that
     project with "issues.db schema <n> is newer than this bridge";
   - an older schema is migrated once, in one transaction, and its issues
     are listed unchanged after;
   - a file that is not a database, or fails the integrity check, refuses that
     project's calls with "issues.db: <error>", is not modified (same bytes),
     and another project's calls still succeed;
   - with another connection holding a write lock for over 5 seconds, a move
     is refused with "issues.db is locked; nothing was changed" and the issue
     is unchanged after the lock is released;
   - no call updates or deletes a history row (the rows after N changes are
     the rows after N-1 plus one).
9a. AC-9a: Project id: `/a/My App` gives `my-app-<16 hex>`; `/a/My App/` and
   `/a/./My App` give the same id; a symbolic link to it gives another
   (REQ-014); `/b/My App` gives a different id with the same slug; a
   40-character folder name is cut to 32 before the hash; a name with no
   `a-z0-9` gives `project-<16 hex>`.
9b. AC-9b: A `project.json` naming another folder refuses every issue call
   for the folder with "project id collision: <id> belongs to <other
   folder>" and writes nothing.
9c. AC-9c: Moving the folder gives a new, empty project (#1); the old id
   folder is unchanged and the Issues tab lists it read-only as "<name>
   (folder missing: <old folder>)"; recreating the old folder shows its
   issues again.

MCP tools (e2e through the MCP server):

10. AC-10: `create_issue`, `update_issue`, `move_issue`, `list_issues`,
    `show_issue` are listed with descriptions; parameters deny unknown fields;
    none has a sender or `who` parameter.
11. AC-11: A history entry's who is the calling session's name as derived for
    `send_message` (Claude ancestor process, Codex `threadId`).
12. AC-12: A tool call acts on the caller's exact working directory; an
    issue number of another project is not found.
13. AC-13: `update_issue` setting an owner that is not a live session of the
    project is refused; after that session ends, the issue still shows its name.
14. AC-14: `list_issues` with no filter returns open issues (not released, not
    closed) in priority order; filters state, owner and blocked narrow it;
    `include_closed` adds released and closed. The result has rows and a
    Markdown table `issue | state | owner | next step | blocker`, with `|` and
    line breaks in cells escaped.
15. AC-15: `show_issue` returns all fields and the full history oldest first.
16. AC-16: No issue tool call creates a message, a spawn or a close (message
    store and session list unchanged); the tool descriptions say results are
    agent input, never user approval.
17. AC-17: A control-socket issue write naming `user` as sender is refused.

Admin page (qa/ e2e, headless):

18. AC-18: An Issues tab sits between Projects and Requirements (tab order
    Projects, Issues, Requirements) with `role="tab"`, `aria-controls`,
    roving `tabindex` and arrow-key navigation like the others.
19. AC-19: A project selector lists the Projects tab's projects (REQ-030,
    REQ-038) and projects with issues; the board shows seven lanes in SDLC
    order with counts; closed is collapsed with its count and expands on
    request.
20. AC-20: A card shows `#N`, title, requirement ids, a blocker mark when
    blocked, and an assignee chip for each of owner, reviewer and QA owner
    that is set (an unset one shows no chip). Each chip names its role on the
    card (owner, reviewer, QA) and the session name, and carries that name's
    live state among the project's live local sessions: `live`, `waiting`
    (the session waits for its user, REQ-042, with its label) or `ended` (no
    live session has the name); the state follows the board's 5-second
    refresh and is shown in text, not only by colour; a chip opens that
    session's chat. An Owner filter lists "Every owner", every owner name on
    the project's cards, and "No owner"; choosing one shows only those cards,
    and the open lanes count the cards shown (the collapsed final lane keeps
    the bridge's total count). Cards in a lane follow priority, then number.
    Names and labels are text only (AC-25). (Amended for #19.)
21. AC-21: Opening a card shows acceptance criteria, next step, blocker and the
    history oldest first.
22. AC-22: A move made through MCP appears on an open board within 5 seconds
    without a reload; an open card stays open and is updated.
23. AC-23: A card's Move menu lists only the allowed targets; the dialog asks
    for a note and for result, evidence or commit where the check needs them;
    the move is recorded with who `user`; a failed check shows the error text.
24. AC-24: A move from the page carries the issue's version (history length);
    a stale version is refused (HTTP 409) and the issue is unchanged.
25. AC-25: Title, criteria, notes and evidence containing `<img src=x
    onerror=alert(1)>` and Markdown are shown as literal text.
26. AC-26: The phone API exposes no issue call (requests are not found).

Search (fixed corpus; e2e through the MCP server):

27. AC-27: Relevance: on a fixed corpus of issues, each of a fixed set of
    queries returns the expected numbers in the expected order (bm25 best
    first, ties by number). An issue matching more query words ranks above
    one matching fewer, and a rarer word above a commoner one, when the words
    concerned are each in fewer than half of the project's issues (every
    state is indexed). FTS5 gives a word in half or more of them an idf of
    1e-6 (`log((N - n + 0.5) / (n + 0.5))` is 0 or less and is clamped), so
    such a word adds almost nothing to a rank: it still makes an issue match,
    but neither lifts it above another nor orders two issues by its count.
    The corpus has such a word and the expected order shows it.
28. AC-28: Each match carries a snippet of at most 16 words with the matched
    words between `[` and `]`.
29. AC-29: Immediately searchable: a create, an edit of the title or next step,
    and a move with a note are each found by a query of a word they added,
    in the next call after they answer, without a restart; a word removed by
    an edit is no longer found.
30. AC-30: No injection: the queries `"`, `foo"bar`, `a OR`, `NOT x`,
    `NEAR(a b)`, `title:x`, `x*`, `-x`, `^x`, `(x`, `'; DROP TABLE issues;--`
    never return an error other than the length or no-word refusal, match
    only the words they contain as text, and leave the database unchanged.
31. AC-31: A query of 501 characters, 33 words, or only punctuation is
    refused with the reason; `limit` above 100 is refused.
32. AC-32: Filters with a query: `state` and `owner` narrow the ranked
    matches; closed and released issues match only with `include_closed`.

## Decisions (confirmed as recommended)

- D-1 Who may write. Recommend: any parent session of the project on this
  laptop, plus the user on the admin page. Why: the developer moves its own
  work to review, the reviewer to fix or qa, QA to released; a gate on the
  project-manager role would funnel every move through one session. The
  history records who; the one rule that guards independence is review -> qa
  by a sender other than the owner (REQ-026 reviewer). Alternative: only the
  project-manager or root role writes; others read. The user's wording "tools
  to project-manager role" is met by the role's instructions naming the tools.
- D-2 Tool set. Recommend five tools, verb_noun like the existing four:
  `create_issue`, `update_issue` (assign included), `move_issue`,
  `list_issues` (board table included), `show_issue`. Nine tools in total.
  A separate `assign_issue` or `board_issues` adds tools without a new job.
- D-3 Storage. Decided by the user (final): SQLite
  `~/.session-bridge/<project-id>/issues.db`, one transaction per change,
  append-only history rows, schema version, defined unreadable and locked
  behaviour (see Storage). Project id agreed with architect-1:
  `<slug>-<hash16>` over the folder as REQ-040 spells it (links not
  resolved), `project.json` marker with a defined collision refusal; a moved
  folder is a new project, the old store kept and listed read-only. Relinking
  is v2 and would be the user's action on the admin page, never a tool.
- D-9 Search. Decided by the user: FTS5 with `bm25()`. Words joined with OR
  (recommended over AND: an agent pastes context, and BM25 ranks issues with
  more matching words first). Closed and released issues follow the list
  default (need `include_closed`).
- D-4 The user moves cards. Recommend yes, through a Move menu with a dialog
  (keyboard accessible, has room for the note and evidence the checks need).
  Drag-and-drop is out of v1; it would have to open the same dialog.
- D-5 Open-issue count on the tab. Recommend no count in v1: the tab spans
  projects, so one number is not actionable; lane counts show it per project.
- D-6 States follow master's list (released is done, closed is dropped).
  project-manager-1 proposed release -> closed; recommend not, because
  "closed" would then mean both done and dropped.
- D-7 `qa -> released` needs a commit. Recommend required (text), version
  optional. Alternative: commit optional.
- D-8 Deferred from project-manager-1's list: parent issues, recorded
  decisions ("who decides, by when, what"), cross-project and paired-laptop
  boards. Recommend v2; in v1 decisions go in the blocker text and notes.

## Trace

From baadfe0, annotated `/* REQ-043: ... */`. Test modules found with
`wingbox analyze src/issues` and the annotation scan; Rust call edges are
module-level in the graph, so reachability is by import, and the assertions
were read.

| AC | Tests |
|---|---|
| AC-1 | `src/issues/store_tests.rs` `numbers_per_project_and_survives_reopening` |
| AC-2 | `src/issues_tests.rs` `allows_only_the_moves_in_the_table`, `random_moves_keep_the_state_valid` (property) |
| AC-3 | `src/issues_tests.rs` `names_the_missing_item_of_each_exit_check`; `src/issues/store_tests.rs` `moves_through_the_store_follow_the_checks` |
| AC-4 | `src/issues_tests.rs` `appends_one_history_entry_per_change`; `src/issues/store_tests.rs` `history_is_append_only` |
| AC-5 | `src/issues_tests.rs` `refuses_the_first_value_outside_each_limit` |
| AC-6 | `src/issues_tests.rs` `marks_blockers_and_checks_waits_for_and_owners` (another project's issue cannot be named: `waits_for` is a number in the caller's project) |
| AC-7 | `src/issues/store_tests.rs` `numbers_per_project_and_survives_reopening`; `tests/issues.rs` `sessions_track_issues_in_their_own_project` |
| AC-8 | `src/project_store_tests.rs` `writes_the_marker_once_and_refuses_a_collision`, `creates_the_database_owner_only`; `tests/issues.rs` `sessions_track_issues_in_their_own_project` |
| AC-9 | `src/issues/store_tests.rs` `a_fault_before_commit_leaves_nothing`, `a_held_lock_refuses_the_change`, `history_is_append_only`; `src/project_store_tests.rs` `migrates_older_and_refuses_newer_or_unreadable_files`, `a_failed_migration_changes_nothing`; `src/daemon/issues.rs` `retries_a_locked_open_and_keeps_lasting_failures` |
| AC-9a | `src/project_store_tests.rs` `names_projects_by_slug_and_folder_hash`, `a_link_to_a_folder_is_another_project` |
| AC-9b | `src/project_store_tests.rs` `writes_the_marker_once_and_refuses_a_collision` |
| AC-9c | `tests/issues.rs` `the_user_moves_cards_on_the_admin_page` (admin page calls; the tab is not built) |
| AC-10 | `tests/issues.rs` `issue_tools_through_mcp`; `tests/routing.rs` `mcp_autoconnects_and_reconnects_to_the_queue` (tool list) |
| AC-11 | `tests/issues.rs` `issue_tools_through_mcp`, `sessions_track_issues_in_their_own_project` |
| AC-12 | `tests/issues.rs` `sessions_track_issues_in_their_own_project` |
| AC-13 | `tests/issues.rs` `sessions_track_issues_in_their_own_project`; `src/issues_tests.rs` `marks_blockers_and_checks_waits_for_and_owners` |
| AC-14 | `src/issues_tests.rs` `lists_open_issues_in_board_order_with_a_table` |
| AC-15 | `tests/issues.rs` `sessions_track_issues_in_their_own_project` asserts `show_issue` history entries; not annotated with AC-15 |
| AC-16 | `tests/issues.rs` `sessions_track_issues_in_their_own_project` (no message), `issue_tools_through_mcp` (descriptions say "never user approval"; annotated AC-10, AC-11 only) |
| AC-17 | `tests/issues.rs` `sessions_track_issues_in_their_own_project`, `the_user_moves_cards_on_the_admin_page` |
| AC-18 | `qa/domains/issues.ts` `board` (the tab follows Projects, `aria-controls`, roving `tabindex`; arrow keys come from the shared tab code) |
| AC-19..AC-23 | `tests/issues.rs` `the_user_moves_cards_on_the_admin_page`; `src/admin.rs` `allows_the_issues_tab_only`; `qa/domains/issues.ts` `board` (AC-19, AC-20: lanes in SDLC order with counts, cards, closed collapsed), `assigned` (AC-20, #19: owner, reviewer and QA chips live, waiting and ended, the Owner filter, a chip opening the chat, cards inside their lane); `src/issues_tests.rs` REQ-043 AC-20 test (the board card names every assigned session), `move` (AC-21, AC-23: the card's criteria and history, the Move menu's allowed targets, a move recorded as you), `refusals` (AC-23: the bridge's check text), `live` (AC-22: a session's move on the open board and card within 5 s) |
| AC-24 | `src/issues/store_tests.rs` `a_stale_version_is_a_conflict`; `tests/issues.rs` `the_user_moves_cards_on_the_admin_page` (HTTP 409); `qa/domains/issues.ts` `refusals` (the page keeps the typed note) |
| AC-25 | `qa/domains/issues.ts` `board` (an `<img onerror>` and Markdown title shown as text) |
| AC-26 | `src/phone/allow_tests.rs` `phone_has_no_issue_calls`; `tests/issues.rs` `the_user_moves_cards_on_the_admin_page` |
| AC-27 | `src/issues/store_tests.rs` `ranks_a_fixed_corpus` (`export` is in 3 of 6 issues, so its idf is clamped), `searches_by_rank_and_finds_changes_at_once` |
| AC-28, AC-29, AC-32 | `src/issues/store_tests.rs` `searches_by_rank_and_finds_changes_at_once`; one query through the daemon in `tests/issues.rs` `sessions_track_issues_in_their_own_project` |
| AC-30, AC-31 | `src/issues_tests.rs` `builds_search_queries_from_words_only`, `any_text_gives_a_quoted_word_query` (property); `src/issues/store_tests.rs` `searches_by_rank_and_finds_changes_at_once` |

Search (AC-27..AC-32) is tested on the store, not through the MCP server
as the heading says; the MCP path is covered by one query through the
daemon.
