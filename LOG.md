# Working log

## 2026-11-30 - Issue: #119; Release: #121

Implemented declarative project workflows and persistent version-bound issue playbooks
in the existing Workflow/IssueStore owners. Added SVG editing, transactional evidence,
admin recovery and exact-target durable pipeline handoffs. Removed procedural
permission/round-count blockers so authorized independent delivery can continue.
Preserved approval holds, stale-attempt rejection and uncertain-send protection.

Verified affected issues (81), domain (13), workflow service/property (4), phone/MCP
filters, frontend (23), formatting, Clippy and real CDP project save/restart isolation
(9 checks). Counts across filters overlap. See docs/design/119-verification.md for
commands, failure corrections, graph reach and runtime boundaries. No installation
or release publication performed.

### CI correction - Issue: #119; Release: #121

macOS CI run 46431916822 failed the repository register import check (495 passed,
1 failed): REQ-059 was wrapped across lines instead of the established one-line
register format. Joined the entry without changing its words or the judging test.
Original job log retained in .wingbox/ci-macos-141893619095.log. Follow-up CI
verification pending; prior local passes do not imply CI acceptance.

### UI CI correction - Issue: #119; Release: #121

Original UI CI had 79 passes, 2 failures and 11 skips. The new playbook event
list reused .issue-history before the actual lifecycle history. Gave it its own
.playbook__history class while retaining styling; existing QA assertions unchanged.
Direct CDP renderIssueDialog reproduction failed before (created/moved false, two
matches) and passed after (both true, one match). Node syntax and diff checks pass.
Rebuilt embedded UI verification remains with the replacement CI run.

### State-filter CI correction - Issue: #119; Release: #121

CI b36929a passed Windows tests but exposed a macOS issue API regression:
state=["nowhere"] returned an empty page instead of the existing error. Restored
validation against the current workflow and each persisted pinned workflow, including
the no-store case. Existing tests unchanged. cargo test --test issues with one test
thread passed all 7, including the exact failing scenario; original CI failure retained
in .wingbox/ci-macos-b36929a.log. No unrelated source changed.

All-target locked Clippy with warnings denied passed after the state-filter fix.
The rebuilt UI CI job on b36929a completed SUCCESS, confirming the history fix.
