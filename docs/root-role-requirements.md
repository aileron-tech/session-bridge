# Root replaces the master preset (board #28)

Status: master's spec (2026-11-29); D-1..D-5 confirmed by the root session as
recommended; target 0.7.0. Amends REQ-026 (preset roles),
REQ-024 (channel posts without a mention), REQ-030 (the coordinator shown on
the Projects tab), REQ-034 (the
first prompt's decision address) and REQ-028's built-in root prompt.
Register entries: [requirements.md](requirements.md). The user asked:
"merge master instructions and role to root role, remove master role, it is
confused". The user's own role files are already changed (root.md holds the
orchestration text, master.md removed); this spec is the product side.

Code: `src/role_presets.rs` (`MASTER_PROMPT`, `PRESETS`), `src/roles.rs`
`with_presets`, `src/spawn.rs` `ROOT_PROMPT`, `src/projects.rs` `master()`,
`src/daemon/spawning.rs` (the first prompt's decision address). wingbox
impact: role_presets.rs reaches roles.rs and roles_tests.rs directly (11 in
all); projects.rs has 7 direct dependents (projects_tests.rs, phone allow
and its tests, protocol.rs, daemon.rs, daemon/spawning.rs).

## Rules

- R-1 Presets: the bridge offers `researcher` and `reviewer` (REQ-026); it
  no longer offers `master`, on a new install or on an upgrade where it was
  never offered.
- R-2 Existing installs: a `master` role the user has (offered before, or
  their own) stays as it is: its file (`roles/master.md`, REQ-037), its text,
  its assignments and the `presets` record in `roles.json` are never
  changed, deleted or rewritten by the upgrade. It is an ordinary user role
  from then on; the user may delete it, and it is not offered again.
- R-3 Root prompt: the built-in root prompt (`ROOT_PROMPT`, REQ-028) gains
  the orchestration parts of the master preset that apply to any project:
  coordinating the project's sessions and kickoff, deciding instead of
  asking the user interactively, and reporting to the user's channel. The
  user's own `root.md` wins wherever it exists (REQ-037: role files are never
  replaced).
- R-4 The project's coordinator shown on the Projects tab (`master()`,
  REQ-030; display only): the session the user chose, else the live local session of the project that holds root (REQ-028:
  by session id or launch, not by the name `root`), else a session whose name
  or role contains `master` (kept for installs that still have that role,
  D-2), else `lead`, else the first by name. Several root holders: the first
  by name.
- R-4a A channel post without a mention (REQ-024) goes to the channel's
  default recipient when one is set; a set default that is not live is
  refused as today, never replaced. With no default set, it goes to the live
  root holder of the project (first by name if several); with none, it is
  refused as today ("no mention"). It never falls through `master()`'s
  chain to `master`, `lead` or the first name (decided by the root session,
  2026-11-29, on developer-2's question).
- R-5 Wording the user sees: the Projects tab, the channel and the first
  prompt call the default recipient "root session" when it holds root, and
  "coordinator" otherwise (D-3); the roles and templates already say "root
  session".
- R-6 Nothing else changes: root's powers and limits (REQ-028), the user's
  explicit choice (kept by name in `channels.json`), and sessions an agent
  starts (REQ-034) stay as they are.

## Acceptance criteria

1. AC-1: A new role book offers researcher, reviewer and root, not master;
   an upgrade from a book that never offered master does not add it.
2. AC-2: An upgrade with `master` offered before (in `presets`), with its
   file edited by the user, keeps the file byte for byte, the role in the
   list, its assignments, and the `presets` record; deleting it afterwards
   does not bring it back.
3. AC-3: `ROOT_PROMPT` carries the coordination text; a user `root.md` is
   kept and used instead.
4. AC-4: `master()` order (pure, unit-tested): chosen; else the root holder;
   else a `master` name or role; else `lead`; else the first by name. A
   session named `root` that does not hold root is not preferred; two root
   holders give the first by name; a chosen session that is not live falls
   through as today.
5. AC-5: A channel post without a mention goes to the default recipient
   when set (a set default that is not live is refused); with none set, to
   the live root holder; with no root holder, it is refused with the "no
   mention" error even when sessions named `master` or `lead` are live
   (pure test of the mention resolution and an e2e post).
6. AC-6: The Projects tab and the first prompt name the default recipient
   "root session" when it holds root, otherwise "coordinator".
7. AC-7: Existing tests of REQ-026, REQ-030 and REQ-034 pass; only the
   assertions that name the master preset change, each tied to this spec.

## Decisions (confirmed as recommended)

- D-1 Remove the preset, keep the user's role: deleting a user's edited
  file would break REQ-037's "never replace a file" and lose their text.
- D-2 Keep the `master` name match as a fallback after root, before
  `lead`: existing installs that keep a master role and give no one root see
  no change on the Projects tab; dropping it would silently move the shown
  coordinator to `lead` or the first name. Channel posts do not use this
  chain (R-4a). It can be removed in a later
  release once installs have moved.
- D-3 User-visible term: "root session" when the recipient holds root,
  "coordinator" otherwise, replacing "master" on the page. The internal name
  (`master()`, `master_session`) may stay; renaming it is a refactor, not
  this change.
- D-4 The root prompt takes only project-neutral parts of the master text;
  this project's own rules stay in the user's root.md.
- D-5 Out of scope: renaming `channels.json`'s stored key, migrating
  assignments from master to root (a session's role is the user's choice).

## Conflicts checked

- REQ-026 names "master" among the offered presets: amended by R-1, R-2.
- REQ-030 says "else the session named or holding the role `master`, else
  `lead`": amended by R-4 (root first).
- REQ-034 says the first prompt sends decisions "to the project's master the
  user chose": amended by R-5's wording; the address rule is unchanged.
- REQ-028: unchanged except the root prompt text (R-3); root's binding by
  session id is what R-4 uses, so a session merely named `root` gains
  nothing.
- REQ-037 (role files never replaced) is why R-2 keeps the user's file.
