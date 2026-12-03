# Issue #108 / Release #182: remote Codex QA harness

The CI `ui` job runs `bun qa/run.ts` in headless Chrome. Its catalog now
includes `remoteCodex.lifecycle`, which starts a private app-server stand-in
and native-shaped clients, drives the Projects and Chats pages, and checks
that a named client retains `resume --remote unix://` and restarts on the same thread and closes without closing the
server, an unrelated test process or the held rollout. The closed thread stays
out of the session list across subsequent polls. Both launch and restart check
the selected native approval update. This is a stand-in test; it is not
acceptance of a real Codex installation.

## Recovery provenance

The source was recovered from the #82 QA transcript
`42795da4-f3b4-4864-8ad8-e75ceca7f59f.jsonl`: appserver Write at line 1355,
followed by successful edits at 1414 and 1449; smoke Write at 1379 and edit
at 1414; fixture shell writes at 1357 and native C write at 1459; plan Write
at 1295 and successful Edit at 1503. Original files no longer existed on disk.
The following SHA-256 values match the eight-digit prefixes recorded by the
original manifest (line 1492) or the later plan record:

| Original | SHA-256 |
| --- | --- |
| appserver.ts | a84519a5337927e7f68993373c0d91e6c306a56f3c165067ad1274c1990d3f53 |
| qa-plan-82.md | 902a45d71c0996194409f769f59a0c32fe6a1684666b6e71a00f12a8a8381625 |
| codex-hold | 5512c13cd781a039a06472e57b844997004ebbe7640594f11d14e21082f371d0 |
| plain/codex | 4336c13ad651bd881af48cba58ba57537ce7cdcdcda3f37c80c595fcb399fa06 |
| shim/codex | 83dbb623b1cfcfda0dc9c6529db14bf809fedd35b0a9170c28bafae269771a4d |
| src/codex.c | e577da311d1e76a6d92b6fec73842fdeb41487969d39d7129a3c6de9894df5ee |
| smoke.ts | 03b9fd8357a8d0586c075bf1290fa4411655722be22b381694b40d6ab1ad932e |
| mcp_session.py | f0e034d06e552f7ace317c9b9c4e8b5bc8179f3cbd831ebd91ab9e315978b47f |
| README.md | d509d9f9ff01e1feeb39764104d3a954e7a9e4c8dc10d4223060a7c12b2d24ff |

The MCP wrapper was copied into the #82 scratch from a different session. Its
original Write is line 249 of `5f0edb74-b2c7-4cdd-8b68-c73d832a1a39.jsonl`;
tool result 258 confirms success. Its full hash matches the #82 manifest.
Original scratch binaries are not reproduced: the native fixture is compiled
from the matching C source on the test machine. The recovered probe3a Write at
line 1549 was followed by a shell command at 1562 that reported failure after
writing; it was not treated as a successful end-to-end verdict. Recovered
source and observed tool outcomes are retained in `.scratch/issue-108-recovered`.
No historical shell command was executed as part of recovery.

## Adaptation and verification

The server ports the original response modes, request log, thread holder and
turn controls. It adds `config/read` for the current permission contract,
matching `tests/codex_remote.rs:130-136`. Fixture file paths are private to the
QA bridge. The client, holder, shim, refused-shape client and MCP wrapper are
recovered source; the native client is compiled at runtime. Temporary binary
replacement is restored by rename, and the test stops only processes it owns.

Original recovered smoke and adapted-server smoke each passed 15/15 against
an isolated 873a46f bridge. The affected Bun tests passed 6/6 with 30
assertions: complete and malformed client-record handling, control socket
lifecycle and protocol modes, native/shim/plain client termination, and the
wrapper's actual MCP `list_sessions` caller. Headless CDP lifecycle
passed 1/1; its report is `sbqa-report-P3qxu3/report.json` in the system temp
folder. Rust `cargo fmt --check` and `cargo clippy --workspace -- -D warnings`
passed. Strict TypeScript checking of the new TS files passed with Bun 1.4.5
types in an isolated scratch package. C `-Wall -Wextra -Werror -fsyntax-only`
and shell syntax checks passed.

The first QA invocation found no registered scenario. Subsequent runs found a
missing `config/read` response (reports EJVkk8 and NQNh8f), an incomplete
restart permission selection (1HYHBh), and a close attempted before the bridge
recorded the new restart PID (VP7CB4, huCLXy, v4rMgQ and d4m1ci). A socket cleanup test initially failed because it signalled the process after
the socket appeared but before its signal handler was installed; waiting for
the server ready message fixed that test race without changing the cleanup
assertion. The scenario
now waits for `restart_preview` to name the replacement PID; it does not
weaken the close or ownership assertions. Historical reports remain in their
system temporary directories. Hosted CI and real Codex behavior were not run.

Wingbox impact before editing showed `qa/domains/index.ts` reaches `qa/run.ts`;
new files had no prior graph entries. The post-change graph confirms the
scenario is imported by the domain catalog. Since the harness starts the app
server and client scripts by process path, Wingbox does not represent those
runtime edges or list test callers for their internal functions; the actual
Bun and CDP checks above are the evidence for those paths, not a graph
reachability claim.

Independent review of `1caa839` found a client-log readiness race: its fixture
test parsed an existing file before the writer finished the first JSON line.
The original review run failed 3/4 with `Unexpected EOF` and remains in
`.scratch/issue-108-review/tests-1caa839.out` at the shared workspace root.
The correction waits at most five seconds for a newline, then parses the
completed record; a malformed completed record is surfaced immediately.
Two new test-first checks failed with `waitForRecord` undefined before the
correction, then the affected tests passed 6/6. Existing PID, argv and shim
child assertions remain.
