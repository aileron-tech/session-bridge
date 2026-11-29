# REQ-044: Requirements manager and trace, requirements detail

Status: spec locked; D-3..D-9 confirmed by master (D-5 accepted for v1). Tracked as #6. Register entry:
[requirements.md](requirements.md) REQ-044. Depends on REQ-043 (issues,
project id, storage and search rules). Storage decided by the user: per
project SQLite with an FTS5 (BM25) index in the data folder.

## Problem

Requirements are one-line entries in `docs/requirements.md` and tests carry
`/* REQ-NNN: ... */` annotations, but nothing checks the two against each
other: today 44 requirements and about 300 annotations are traced by hand.
There are no levels, no parent links, and no record of how a requirement is
verified. The user asked for a requirements store with ids, a trace script in
the style of DO-178C, tools for the requirements role, links with issues, and a
Requirements tab.

## Scope (v1)

- A requirement store per project: `<data folder>/<project-id>/requirements.db`
  (SQLite, REQ-043's storage rules), with ranked BM25 search.
- Five MCP tools, the requirements role's working set.
- `session-bridge requirements export` and `import`: the store as a Markdown
  register, for review and baselines in git.
- `session-bridge trace`: a static, bidirectional trace with gaps, for local
  use and CI.
- A Requirements tab on the admin page: read, create, edit.

Out of scope v1: DO-178C certification artefacts (PSAC, SDP, SVP, SCMP, SQAP,
SAS), structural coverage (statement, decision, MC/DC), test results (the
trace is static, D-5), system requirements above high level, the phone,
paired laptops, relinking a moved folder's store.

## Storage and configuration control (tradeoff)

The store is outside git, as the user decided: it is shared by every session
of the project on this laptop, keeps a change history per requirement, and
needs no commit to update. The cost, for DO-178C configuration management:

- a change is not reviewed as a diff and is not tied to the commit of the code
  it describes;
- there is no baseline unless one is exported and committed;
- CI and other laptops have no store;
- deleting the data folder loses the requirements unless they were exported.

Mitigation in v1: `requirements export` prints the register (the same bytes
for the same requirements); `requirements export --out docs/requirements.md`
writes it into the repo, and committing it is the baseline and the review.
Without `--out` nothing is written, so no tracked file is overwritten by
default.
`trace --register` runs from that file in CI. A local trace with both the
store and the committed register flags an export that differs from the
store (G-8). Recommendation: export and commit at every change to an approved
requirement, and at least at each release.

`docs/requirements.md` stays this repository's register until the store
ships; then `requirements import docs/requirements.md` moves it into the store
once, and the file becomes the export.

## Data

| Field | Rule |
|---|---|
| id | `REQ-` + at least 3 digits; next = highest + 1 (deprecated included); never reused |
| text | 1..4000 characters; line breaks allowed, other control characters refused |
| level | `high`, `low` |
| parent | low level only: one high-level requirement of the project; required unless `derived` |
| derived | low level only: yes or no (a DO-178C derived requirement, no parent) |
| status | `draft`, `approved`, `deprecated` |
| verification | one or more of `test`, `review`, `analysis` |
| history | who (session name, `user`, or `import` for a `requirements import`), when, fields changed (old and new), note (for an import: "import from <file>") |

Implemented or verified is not stored; it comes from the trace, so it cannot
drift. Linked issues are read from the issues (REQ-043); the store holds no
issue ids.

## Export format

```
# Requirements

- REQ-001: <text>
- REQ-044: <text>
  level: low; parent: REQ-043; status: approved; verification: test, review
```

Requirements in id order, one blank line between entries. The attribute line
appears only when an attribute differs from the defaults (high, approved,
test, no parent) and lists the attributes in the order shown. A line break in
a text is written as a continuation line indented by two spaces. Import reads
`- REQ-NNN:` entries, their continuation lines and attribute line; it ignores
headings and other lines (so the current hand-written file imports).

## Tools (requirements role's working set)

Names follow the bridge's verb_noun pattern. With REQ-043 the bridge has 14
tools.

| Tool | Job |
|---|---|
| `create_requirement` | text, level, parent, derived, verification, note; status `draft` unless given; returns the new id |
| `update_requirement` | any of text, level, parent, derived, status, verification; issues to add or remove (written on the issues, recorded in their history); a note |
| `list_requirements` | filters level, status, `gaps` (only requirements with a trace gap); `query` and `limit`: matches ranked by BM25 over id and text, each with a snippet (REQ-043's query rules) |
| `show_requirement` | attributes, parent, children, issues, code references and tests (file:line), history |
| `trace_requirements` | the trace report for the caller's project: summary, gaps, matrix (as `session-bridge trace`) |

Export and import are CLI only (D-4).

Search follows REQ-043's Search section: FTS5 `bm25()`, words only, each
quoted, joined with OR, the index changed in the change's transaction. A
query `REQ-043` matches the requirement with that id first (its id words
match exactly). The Requirements tab's search uses the same query.

## Trace rules

- Requirements: from the store, or from an exported register with
  `--register <file>`. Code and tests: files git tracks in the project folder
  (`git ls-files`); Markdown files are not code.
- Test reference: a `/* REQ-NNN: ... */` comment directly before a Rust
  function with a test attribute (`#[test]`, `#[tokio::test]`, any
  `#[...::test]`, with other attributes between), or inside or directly before
  a test in a `qa/` or `*.test.ts` file. One comment may name several ids.
- Code reference: any other `REQ-NNN` in tracked non-Markdown files,
  outside Rust string and char literals (raw strings included): a fixture or
  a message names an id without referencing it, so an id inside a Rust
  literal is neither a test nor a code reference. TypeScript and other files
  are scanned as written (not blanked yet).
- Gaps (fail `--check`):
  - G-1 an approved requirement verified by test with no test;
  - G-2 a test with no requirement annotation;
  - G-3 a reference to an unknown id;
  - G-4 a reference to a deprecated id;
  - G-5 a low-level requirement without a high-level parent and not derived,
    or with a parent that is not high level or does not exist;
  - G-6 an approved requirement no issue names (store only);
  - G-7 a released issue naming a requirement with no test (store only);
  - G-8 the project's committed `docs/requirements.md` differs from an export
    of the store (store only, when the file exists).
- G-9 (graph mode only): code that references a requirement (the function
  holding it, by `wingbox`) is reached by no test (`wingbox impact` or
  `usages` lists no test file).
- Mode: graph mode when `wingbox` is installed and the project's graph is
  current for the tracked files; otherwise annotation mode. The report's
  first line names the mode and, in annotation mode, why.
- With `--register`, G-6..G-8 are skipped and the report says "issues not
  available" (CI).
- Draft requirements are listed but raise no gap; review and analysis are
  listed as "manual" and raise no gap.
- Output order: requirements by id; references by file, then line. Same input,
  same bytes.

## Acceptance criteria

Store (pure rules; unit and property tests; daemon tests for persistence):

1. AC-1: Requirements live in `<data folder>/<project-id>/requirements.db`
   (REQ-043's project id) and survive a daemon restart; the next id
   continues. REQ-043's storage criteria (AC-8, AC-9, AC-9b) hold for this
   database with `requirements.db` in the messages: owner-only files, one
   transaction per change, append-only history rows, schema version,
   unreadable and locked behaviour.
2. AC-2: `create_requirement` takes the highest id plus one, deprecated
   included; ids are never reused.
3. AC-3: Refused with the field named: an empty or too long text, an unknown
   level, status or method, a parent on a high-level requirement, a parent
   that is unknown or low level, derived on a high-level requirement, a
   low-level requirement with neither parent nor derived.
4. AC-4: Every create and update appends one history entry (who, when, fields
   old and new, note); a refused one appends none.
5. AC-5: Every write changes only the store: no file in the project folder is
   written and no git command is run.

Export and import (CLI on fixtures):

6. AC-6: Export prints the format above to stdout and writes no file; for
   the same requirements, the same bytes; with `--out <file>` it writes that
   file atomically instead.
7. AC-7: Round trip: import of an export gives the same requirements (property
   test over generated stores; history excluded).
8. AC-8: The current `docs/requirements.md` imports as high-level, approved,
   test-verified requirements with their texts; nothing else becomes an entry.
9. AC-9: Import into a project that already has requirements is refused and
   changes nothing. Each imported requirement's history has one row with who
   `import` and the note "import from <file>" (never `user` or a session
   name), whoever ran the command.

Tools (e2e through the MCP server):

10. AC-10: The five tools are listed with descriptions; parameters deny
    unknown fields; none takes a sender.
11. AC-11: `create_requirement` and `update_requirement` from a session
    without the `requirements` or root role are refused; read tools are
    allowed to any session of the project; history who is the caller.
12. AC-12: Adding issue #N to REQ-X through `update_requirement` adds REQ-X to
    #N's requirements with a history entry on #N; `show_requirement REQ-X`
    then lists #N and `show_issue #N` lists REQ-X.
13. AC-13: The tools act on the caller's exact working directory only.
13a. AC-13a: Search: on a fixed corpus of requirements, fixed queries return
    the expected ids in the expected order with snippets; a create or text
    update is found by the next query; REQ-043's injection queries (AC-30)
    and limits (AC-31) behave the same on `list_requirements`.

Trace (CLI on fixture repositories):

14. AC-14: For a fixture with each gap G-1..G-8, `--check` exits non-zero and
    names each; a fixture without gaps exits 0; without `--check` the exit is
    0 whenever the trace was built.
15. AC-15: Test classification: a comment before `#[tokio::test]` with
    `#[ignore]` between is a test reference; the same comment before a plain
    function is a code reference; an untracked file is not read.
15a. AC-15a: An id inside a Rust string, raw string or char literal
    (`"/* REQ-010: x */"`, `r#"REQ-011"#`) is neither a test nor a code
    reference; the same id in a TypeScript string still counts as a code
    reference; on this repository `src/trace_tests.rs`'s fixtures raise no
    G-3 or G-4.
16. AC-16: `--format md` and `--format csv` hold the same rows; two runs give
    identical output.
17. AC-17: With `--register`, the trace needs no running bridge, skips G-6..G-8
    and says "issues not available".
18. AC-18: On this repository the trace runs in under 5 seconds in
    annotation mode.
18a. AC-18a: With no `wingbox` on PATH, or a graph older than a tracked file,
    the trace runs in annotation mode, says why, and raises no G-9; in graph
    mode a fixture with a referenced function no test reaches raises G-9.

Admin page (qa/ e2e, headless):

19. AC-19: A Requirements tab after Issues with the same tab pattern; a
    project selector as on Issues.
20. AC-20: The tree shows high-level requirements with their low-level
    children; filters and search narrow it; "No requirements match" when none.
21. AC-21: The detail shows text, attributes, parent, children, issues, code
    references, tests and history; an issue opens its card on the Issues tab;
    a requirement id on an issue card opens it here.
22. AC-22: The trace summary on top shows counts per gap and opens the list
    filtered to that gap.
23. AC-23: The user creates and edits a requirement; history who is `user`; a
    stale edit is refused (HTTP 409); text with HTML or Markdown is shown
    literally.
24. AC-24: A change made through MCP appears within 5 seconds while the tab is
    visible.

## DO-178C mapping (support, not compliance)

Table and section references follow DO-178C's structure; objective numbers
are to be checked against the standard text, which is not in this repository.

| Part | Supports |
|---|---|
| Levels, parent links, derived flag | Sections 5.1-5.2 (high-level, low-level and derived requirements); Table A-2 (requirements developed) |
| Status, verification method, review on the page | Table A-3 (high-level requirements verifiable, accurate, consistent); Table A-4 (low-level requirements traceable to high level: G-5) |
| Code references | Table A-5 (source code traceable to low-level requirements); section 5.5 (development traceability) |
| Test references, G-1, G-2 | Table A-6 (object code complies with high- and low-level requirements); Table A-7 (test coverage of high- and low-level requirements); section 6.5 (verification traceability) |
| Matrix output | Section 11.21 (Trace Data) |
| History per requirement, export committed to git, ids never reused, G-8 | Table A-8 (configuration identification, baselines, change control, traceability); weakened by the store outside git, see the tradeoff above |
| Issues column, G-6, G-7 | Problem reporting and change control (section 7.2) |

Not supported: structural coverage (Table A-7 objectives at statement,
decision and MC/DC level), review of test results (D-5), tool qualification of
the trace (DO-330).

## Decisions (recommendation first; master to confirm)

- D-1 Where requirements live: decided by the user (final), SQLite
  `requirements.db` in the data folder.
  The tradeoff and the export mitigation are above.
- D-2 Where the issue link is stored. Recommend: on the issue only (REQ-043);
  `update_requirement` with issues edits the issues. One copy, no drift.
- D-3 Who writes. Recommend: sessions holding the `requirements` or root role,
  and the user on the page; reads for every session of the project. The
  register is the spec, and roles are given only by the user (REQ-026).
  Roles are assigned by session name (REQ-026), so a session that takes a
  role holder's name also writes requirements, and history records the
  name; only root is bound to the session id (REQ-028).
  Alternative: any project session, as for issues.
- D-4 Export and import as CLI only, not tools. Recommend: an export writes
  into the source tree, so the agent runs it from its shell (its own native
  approval applies) and commits it; the bridge service keeps out of source
  trees. Keeps the tool count at 14.
- D-5 Test results. Recommend: v1 is static and says "no test", not "no
  passing test". The qa runner and `cargo test` share no result format, so a
  results input is v2. Master asked for "no passing test" in G-7; accept this
  or reopen it.
- D-6 Tests without a requirement (G-2). Recommend: a gap, with CI in observe
  mode first (report only) until the existing tests are annotated.
- D-7 Low-level ids. Recommend: one `REQ-` sequence for both levels, so the
  existing annotation form works unchanged. Alternative: an `LLR-` prefix.
- D-8 Titles. Recommend: none; text only, lists show the first 100
  characters. A title would be one more field to keep in step.
- D-9 Page editing. Recommend: read, create and edit (no delete; deprecate
  instead), as master leans.
- D-10 Import in v1. Recommend: yes. It is small, makes the round trip
  testable (AC-7), and moves this repository's register into the store.
- D-11 Moved folders: as REQ-043 (agreed with architect-1): a new id,
  starting empty, the old store kept. Before moving, `export`; after,
  `import`. A relink is v2.
- D-12 Wingbox. Use `wingbox ... --json` when installed and the graph is
  current for the tracked files: functions per code reference, test
  reachability (G-9). Otherwise the annotation scan alone, and the report
  names the mode and the reason (not installed, no graph, stale). G-9 fails
  `--check` only in graph mode, so CI without a graph is not affected.

## Trace

No test covers REQ-044 yet. Planned:

| AC | Test (to write, annotated `/* REQ-044: ... */`) |
|---|---|
| AC-1..AC-5 | unit + property tests of the requirement domain; daemon test with `SESSION_BRIDGE_STATE` |
| AC-6..AC-9 | CLI tests on fixtures |
| AC-10..AC-13a | MCP e2e in `tests/`; search on a fixed corpus |
| AC-14..AC-18 | `tests/trace.rs` on fixture repositories |
| AC-19..AC-24 | `qa/domains/requirements.ts`, headless |

## Amendment A-1: requirement numbers carry their issue numbers (board #19)

Status: master's reading, confirmed by master (2026-11-29); design by
architect-1, build by ui-ux-2, target 0.7.0. The user asked: "requirment
number should contain issue number".

Assumption (master, not asked of the user): the user wants to see, wherever
a requirement number appears, which issues it belongs to; the id itself
stays `REQ-NNN`. If the user meant ids that embed the issue number, D-14
records why that was rejected and the decision returns to the user.

### Rules

- Label: wherever the bridge shows a requirement number, it shows its label:
  the id followed by the numbers of the issues that name it (REQ-043's link,
  still stored only on the issue), ascending, each `#N`, separated by spaces:
  `REQ-051 #6`, `REQ-028 #13 #14 #15`. A requirement no issue names shows its
  bare id. Released and closed issues count; a list view may show the first
  three and `+n` with the full list on hover and in the detail.
- Places: the Requirements tab (tree, list, detail, search results); the
  trace report (matrix and reverse table, all formats); the export and so
  the register (`docs/requirements.md`); the requirement tools' results
  (`list_requirements` rows and table, `show_requirement`, the results of
  `create_requirement` and `update_requirement`) carry `label` beside `id`;
  an issue's requirement ids on the Issues tab and in `show_issue` stay bare
  ids (the issue number is already there).
- Export: the attribute line gains `issues: #6, #12` after the other
  attributes whenever the requirement has issues; import ignores it (links
  live on the issues and are not imported). A link added or removed changes
  the export, so G-8 reports the register as out of date until it is
  exported again.
- Ids stay the only input: tools, annotations (`/* REQ-NNN: ... */`), the
  trace scan and import read `REQ-NNN` only; a label given where an id is
  expected is refused naming the id form. The trace never reads issue
  numbers from code.
- Link at creation: `create_requirement` takes optional `issues` (issue
  numbers of the project). All of them are checked before anything is
  written; then the requirement is created and each issue linked, recorded
  in that issue's history. Requirements and issues live in two databases
  (`requirements.db`, `issues.db`, WAL), which share no atomic commit, so a
  failure after the creation is reported naming each step done and not done,
  and never retried (as AC-12 for `update_requirement`). The Requirements
  tab's create form offers the same. A requirement created for an issue is
  linked to it at once; the requirements role's instructions say so.
- Labels in annotations: the trace scan reads `REQ-NNN` followed by ` #`
  and a digit as a label, not as a test or code reference, so a test
  annotated only with a label counts as unannotated (G-2).

### Acceptance criteria

25. AC-25: The label of a requirement named by issues #6 and #12 is
    `REQ-051 #6 #12`; with no issue it is `REQ-051`; numbers ascend; a
    property test: the label's numbers are exactly the issues that name the
    id, for random link sets.
26. AC-26: `list_requirements`, `show_requirement`, `create_requirement` and
    `update_requirement` results carry `label`; the list table shows labels;
    passing a label as `id` is refused naming the `REQ-NNN` form.
27. AC-27: The export writes `issues: #6, #12` in the attribute line of a
    linked requirement and nothing for an unlinked one; import of that export
    into an empty project creates the requirements with no links and the
    same text and attributes; two exports of the same store are identical.
28. AC-28: After a link is added, `trace --check` reports G-8 for a
    committed register exported before it.
29. AC-29: `create_requirement` with `issues` checks every issue before
    anything is written, then links them, each recorded in the issue's
    history; with an unknown issue nothing is created and the refusal names
    the number; a failure after the creation names each step (as AC-12).
30. AC-30: The trace report's matrix and reverse table show labels in md
    and csv; `/* REQ-051 #6: ... */` is neither a test nor a code reference,
    and a test annotated only so is reported as G-2.
31. AC-31: The Requirements tab shows labels in the tree, list, detail and
    search results, updated within 5 seconds of a link change on the board;
    the create form links issues; labels are text only.

### Decisions (D-13..D-15 confirmed by master)

- D-13 Display, not identity: the issue numbers are a derived label, never
  stored on the requirement, so they cannot drift from the links.
- D-14 Rejected: ids that embed the issue number (`REQ-6-1`, `REQ-051-6`).
  (a) Ids must be stable: every test annotation, detail doc, history entry
  and the export cite them, and DO-178C configuration identification (Table
  A-8) needs ids that never change. (b) A requirement links several issues
  (REQ-028: three) and gains more over time; an id can embed only one. (c)
  Issue numbers are not stable here: this project's board was renumbered on
  2026-11-28 (#16 became #7). (d) A requirement can exist before its first
  issue.
- D-15 The register becomes the export: once A-1 lands, `docs/requirements.md`
  is regenerated by `requirements export`, not edited by hand, so the labels
  in it stay true.
