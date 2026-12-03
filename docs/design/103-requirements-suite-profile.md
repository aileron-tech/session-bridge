# Issue #103 / Release #182: requirements-suite profile

The release goal is source-backed launch and regression investigation. On
released source `873a46f045ca1ca865e333b8dde0d4652811bb93`, the normal
parallel requirements suite passed 11/11 in 10.498 s wall time. This does not
reproduce the old report of 19.7/18.9/13.7 s against 10.4/9.6/9.8 s: those
were different historical trees and conditions, not paired measurements here.
No product performance regression is established.

## Method and results

On macOS x86_64, Rust 1.95.0 (`59807616e`), an isolated archive of the exact
commit was compiled using `cargo test --locked --test requirements --no-run`.
The warmed existing target build reported 6.34 s; compilation is excluded from
the test timings. The resulting test executable ran once with its default
parallelism, followed by each of its 11 cases individually with `--exact`,
measured using Python `time.monotonic()`. The entire parallel suite passed,
as did every isolated case. Individual cases are separate process runs with
separate fixtures, so their times cannot be summed to explain parallel wall
time. Times include test setup and process overhead.

| Isolated test | Wall time (s) |
| --- | ---: |
| root_writes_only_for_the_session_holding_it | 7.125 |
| a_locked_issue_store_is_reported_step_by_step | 6.195 |
| requirement_tools_through_mcp | 5.009 |
| concurrent_links_to_one_issue_both_survive | 2.589 |
| the_bridge_traces_the_store_and_the_issues | 2.037 |
| creating_with_issues_links_them | 1.813 |
| linking_issues_writes_on_the_issues | 1.213 |
| export_and_import_through_the_cli | 1.172 |
| an_unchanged_field_does_not_block_links | 1.164 |
| sessions_need_the_requirements_role_to_write | 1.118 |
| the_user_edits_on_the_admin_page | 0.936 |

## Phase measurements

Temporary instrumentation in an isolated copy, without removing assertions,
measured fixture setup and selected operations. These runs differ from the
uninstrumented baseline and are diagnostic samples, not benchmarks:

- The locked-store case took 6.302 s, including 677 ms setup and 5012 ms for
  the locked RPC. `tests/requirements.rs:784-798` holds an exclusive lock;
  `src/project_store.rs:151-155,171-205` sets the intended 5000 ms clock
  budget. This is a deliberate lock-handling test, not evidence of an
  avoidable normal-operation cost.
- The MCP case took 4.953 s, including 675 ms setup and 3167 ms waiting for
  caller discovery. The fixture writes a session after startup and polls for
  it (`tests/requirements.rs:863-885`); periodic discovery runs every three
  seconds after the previous run (`src/daemon.rs:1874-1892`). The sample is
  consistent with fixture discovery timing; it does not measure a user
  latency distribution.
- The root-identity case took 7.13 s, including 793 ms setup, 5158 ms for the
  root-role assignment, 1038 ms for impostor discovery, 3 ms for refusal and
  58 ms for the final write. Setup binds the reader inbox but never accepts it
  (`tests/requirements.rs:58-72,97-112`). Role assignment sends a prompt
  (`src/daemon.rs:875-913`); message writes have a 5 s limit
  (`src/transport.rs:113-125,129-162`). In a separate controlled fixture
  experiment, accepting and draining the reader inbox delivered 8830 bytes,
  the assignment took 154 ms, and the original identity assertions passed.
  The full test took 4.06 s, with 801 ms setup and 3000 ms impostor discovery.
  These observations support unread fixture backpressure as the cause of the
  approximately five-second assignment delay; the write timeout itself was
  not instrumented directly, and the two runs have different scheduling.

No product change is justified by these samples. A future test-only change
could make the fake inbox consume the role prompt, provided it preserves the
identity assertions and verifies the intended fixture behavior; that is not
implemented here. The old 0.7.0 versus 0.6.4 difference remains unexplained
without a comparable paired run. No full suite, formatter or linter was run
for this documentation-only diagnosis.

## Evidence and boundaries

The Wingbox graph was built single-threaded on the isolated 873a46f archive;
`wingbox analyze tests/requirements`, `tests/lan/common`, `src/project_store`,
`src/transport`, `src/daemon`, and `src/roles` identified the setup and
request paths. `wingbox impact tests/requirements.rs` before temporary
instrumentation reported zero dependents. Graph queries missed some enum
variant references; literal `rg` on `AssignRole` and timeout strings was the
fallback. No tracked product or test source was edited.

Original logs and scripts are under `.scratch/issue-103-profile/`. The timing
JSON SHA-256 is `0579908bbfd702e663a602aa0848afe60cdec108bd3253bd7c6defd6bc998565`;
the root detail and drain output SHA-256 values are
`38b6c8ff7f2059b6be74ca71ca0b18edd057d136e944bac5d79910710db21ef3` and
`24c95b5757af2b2704324f814ce6f657dcba5e8f5c52c3b64e7c6ed67aba91db`.
The final temporary instrumented source is preserved there under its SHA-256
`0ea6f441f3e61fe7ae92b5ed6eb5b12a1bd49393f41189073952e4ef9023fc4b`.
