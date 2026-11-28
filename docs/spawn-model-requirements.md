# REQ-045: Role start defaults and spawn model and effort, requirements detail

Status: implemented in 9a42a1d; spec locked, D-1..D-6 confirmed by master
(D-3 is master's instruction). Tracked as #7. Register entry:
[requirements.md](requirements.md) REQ-045. Changes REQ-026, REQ-028,
REQ-034, REQ-037. qa-1 ran AC-1..AC-15 on the real flow, except the phone
part of AC-3 (needs a phone on the LAN; covered by a unit test).

## Problem

Every started session runs on the agent's default model and effort unless the
user puts `--model` or `--effort` in the Run tab's extra flags, which apply to
every session they start and never to sessions an agent starts (REQ-034). The
user wants per-role defaults (agent, model, effort) and a per-spawn override
by the user and the root agent; without either, nothing changes.

## Facts from the installed agents (2026-11-28)

| Agent | Model flag | Effort flag | Effort values |
|---|---|---|---|
| Claude Code 2.1.332 | `--model <model>` (alias `fable`, `opus`, `sonnet`, or full name) | `--effort <level>` | low, medium, high, xhigh, max |
| codex-cli 0.172.0 | `-m, --model <MODEL>` | `-c model_reasoning_effort="<v>"` (config key) | none, minimal, low, medium, high, xhigh, max, ultra, persistent (`ReasoningEffort`, `vendor/codex/codex-rs/protocol/src/openai_models.rs:74`; its `Custom` variant is not offered) |

Source today: `src/spawn.rs` `allowed_flag` lets the user put `--model`,
`--effort` (Claude) and `-m`, `--model`, `-c` (Codex) in extra flags;
`run_args` adds extra flags only when `by_user`; `Request::Spawn` requires
`agent`.

## Scope (v1)

- Role defaults on the Roles tab: agent, and per agent model and effort, each
  optional.
- Spawn overrides: admin page, CLI, `spawn_session`.
- Validated values passed as the bridge's own flags.

Out of scope v1: changing the model or effort of a running session, checking
a model name against the agent's catalogue, per-project defaults, the phone.

## Acceptance criteria

Defaults (unit tests on settings; admin e2e):

1. AC-1: The Roles tab saves and shows a role's default agent and per-agent
   model and effort, each optional; they survive a restart (`roles.json`).
2. AC-2: Renaming a role keeps its defaults; deleting it removes them; a
   role file edit on disk (REQ-037) leaves them.
3. AC-3: A phone's role save, the control socket and MCP cannot change
   defaults (refused or ignored, defaults unchanged).
4. AC-4: Saving a Claude effort `ultra`, a Codex effort `Custom`, a model
   `-x`, a model with a space, `;` or `=`, or a model of 101 characters is
   refused with the allowed values; nothing is saved.

Resolution (pure function; unit and property tests):

5. AC-5: For each combination of (spawn value: set or not) x (role default for
   the agent: set or not), the value used is spawn, else role default, else
   none, and its source is reported; a Claude default never applies to a
   Codex spawn of the same role, and the reverse.
6. AC-6: With neither a spawn value nor a default, the arguments are exactly
   today's (no model or effort flag).
7. AC-7: A spawn without an agent uses the role's default agent; with neither,
   it is refused ("choose an agent: the role has no default agent").

Arguments (unit tests on `run_args`):

8. AC-8: Claude gets `--model <m>` and `--effort <e>`; Codex gets `-m <m>` and
   `-c model_reasoning_effort="<e>"`; each value is its own argument.
9. AC-9: A session an agent starts (root `spawn_session`, CLI, control
   socket) gets the model and effort flags and still no extra flags,
   approvals or user instructions (REQ-034 tests unchanged).
10. AC-10: For a session the user starts, a chosen model removes `--model`
    (Claude) or `-m`, `--model`, `-c model=...` (Codex) from the extra flags
    for that session, and a chosen effort removes `--effort` or
    `-c model_reasoning_effort=...`; with no chosen value the extra flags are
    passed as before.
11. AC-11: The launched terminal command still runs only
    `session-bridge launch <token>` (REQ-028); the model and effort are not
    in any shell or AppleScript text.

Interfaces (e2e):

12. AC-12: `spawn_session` accepts optional `model`, `effort` and an optional
    `agent`; unknown fields are refused; an invalid value is refused before
    any terminal opens.
13. AC-13: `session-bridge spawn <agent> <role> --model <m> --effort <e>`
    works; the old form `spawn <agent> <role> [--project <p>]` still works.
14. AC-14: The admin page's spawn form (Projects tab, channel) shows the
    role's defaults as the preselected values, labelled as role defaults or
    "agent default", offers only the agent's effort values, and its preview
    shows the arguments.
15. AC-15: The spawn result names the model and effort used and the source of
    each.

## Decisions (confirmed as recommended)

- D-1 Defaults per agent within a role (a Claude model and a Codex model),
  not one model per role. A model name means nothing to the other agent.
- D-2 Model validation by form, not by catalogue: neither agent offers a
  stable list, and aliases change. An unknown but well-formed model is the
  agent's error in its own terminal. The character set keeps the value a
  single safe argument that cannot be read as a flag.
- D-3 Effort values: exactly the enums above (master's instruction); update
  them with the vendored Codex and the installed Claude version.
- D-4 CLI keeps the agent positional and required (an optional positional
  would make `spawn claude` ambiguous for a role named `claude`); MCP and the
  admin page may leave the agent out when the role has a default.
- D-5 A chosen value replaces the same setting in the Run tab's extra flags
  for that session, so there is one flag per setting, and the user's
  explicit spawn choice wins over their general flags.
- D-6 Defaults are kept in `roles.json` (REQ-037 lists what it keeps; this
  adds the defaults), not in the role's Markdown file, which holds only the
  instructions; admin page only, as for other run settings (REQ-034).

## Trace

From 9a42a1d, annotated `/* REQ-045: ... */` (qa/: `/** REQ-045 ... */`).
Modules found with `wingbox analyze src/spawn/choice`, `analyze
src/spawn/cli` and `boundary src/spawn/choice`, tests with the annotation
scan; Rust call edges are module-level in the graph, so reachability is by
import (`src/spawn/choice` is imported by `choice_tests`, `tests/spawn.rs`,
`phone/allow_tests`, and by `spawn`, `roles`, `protocol`, `daemon`).

| AC | Tests |
|---|---|
| AC-1 | `src/roles_tests.rs` `keeps_role_start_defaults`; `src/spawn/choice_tests.rs` `role_defaults_round_trip_and_refuse_invalid_values`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort`; `qa/domains/roles.ts` `defaults` |
| AC-2 | `src/roles_tests.rs` `keeps_role_start_defaults`, `drops_stale_and_invalid_start_defaults_on_load`; `src/role_files_tests.rs` `start_defaults_survive_file_edits_and_go_with_the_file` |
| AC-3 | `src/phone/allow_tests.rs` `phone_may_not_set_role_start_defaults` (phone); `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort` (control socket); MCP has no defaults tool |
| AC-4 | `src/spawn/choice_tests.rs` `refuses_malformed_models_and_unknown_efforts`, `role_defaults_round_trip_and_refuse_invalid_values`; `src/roles_tests.rs` `drops_stale_and_invalid_start_defaults_on_load`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort`; `qa/domains/roles.ts` `defaults` |
| AC-5 | `src/spawn/choice_tests.rs` `spawn_value_else_role_default_else_none` (all combinations) |
| AC-6 | `src/spawn_tests.rs` `an_empty_choice_changes_no_argument` |
| AC-7 | `src/spawn/choice_tests.rs` `the_agent_comes_from_the_spawn_else_the_role`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort` |
| AC-8 | `src/spawn/choice_tests.rs` `choice_flags_are_the_agents_own` |
| AC-9 | `src/spawn_tests.rs` `chosen_model_and_effort_become_one_flag_each`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort` |
| AC-10 | `src/spawn/choice_tests.rs` `strips_the_chosen_setting_in_every_spelling`; `src/spawn_tests.rs` `chosen_model_and_effort_become_one_flag_each` |
| AC-11 | `src/spawn_tests.rs` `the_terminal_command_carries_no_model_or_effort` |
| AC-12 | `src/mcp.rs` `spawn_session_takes_model_and_effort`; `src/admin.rs` `finds_unknown_spawn_fields`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort` |
| AC-13 | `src/spawn/cli_tests.rs` `reads_the_spawn_arguments`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort` |
| AC-14 | `qa/domains/roles.ts` `startWithDefaults` |
| AC-15 | `src/mcp.rs` `spawn_session_takes_model_and_effort`; `tests/spawn.rs` `role_defaults_choose_the_agent_model_and_effort` |

Every AC has a test. Not reached by a test on the real flow: the phone part
of AC-3 (unit test only; qa-1 did not run a LAN phone).
