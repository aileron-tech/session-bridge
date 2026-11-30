# Issue: #119 - verification

Release: #121. REQ-059. Base: 593056e674ae1f99c887ba1bbc57ffb2498f12da.

Implemented project workflow overrides, SVG editing, version-pinned issue playbooks,
transactional evidence and targeted durable handoffs. Existing Workflow and IssueStore
remain the authorities. Removed procedural permission and fixed-round stop gates;
actual approval holds, identity checks and uncertain-delivery protection remain.

## Executed checks

Cargo commands used CARGO_BUILD_JOBS=1 and CARGO_TARGET_DIR=target-delivery.

| Check | Result | Local evidence |
| --- | --- | --- |
| cargo test --lib issues:: -- --test-threads=1 | 81 passed | .wingbox/delivery-issues-final.log |
| Compiled library delivery:: tests | 13 passed | .wingbox/delivery-domain-final.log |
| Workflow, phone allowlists, MCP schema filters | 15, 17, 3, 1 passed; overlapping filters, not additive | .wingbox/delivery-other-unit.log |
| outbox_is_atomic_single_target_and_recovers_uncertain_without_resend | 1 passed after cross-generation regression added | .wingbox/delivery-outbox-final.log |
| cargo test --test workflow -- --test-threads=1 | 4 passed, real local service plus 64-case property check | .wingbox/delivery-workflow-final.log |
| cargo clippy --workspace -- -D warnings | passed | .wingbox/delivery-clippy-verified.log |
| cargo fmt --all -- --check; git diff --check | passed | final terminal output |
| Frontend Bun tests | 23 passed, 85 assertions | workflow UI agent evidence |
| node --check for admin.js and workflow.js | passed | terminal output |
| Real daemon and headless Chrome through CDP | 9 checks passed, no browser exceptions | /private/tmp/sb119-live-ui-xCLW6x/report.json |

Browser checks cover actual SVG save, reload persistence, project isolation, sidebar
version and daemon restart persistence. Report SHA256:
59a8c9194eb35bf5f6b65a9f4e2269998affd3297e8256dce9a870cedb649ae4.
Synthetic-only screenshot: /private/tmp/sb119-live-ui-xCLW6x/workflow.png;
SHA256 6041a6fcc53c377bb3da3dcfb917b2a35887a3304a8239f2ad8cc415e56d0e9b.
Verified binary SHA256:
d618260018460f070937632286819392d0949a77dcd09155c93683c161c37143.

Initial failures retained in .wingbox logs: checked SQL timestamp conversions;
private-directory test setup; historical migration fixture setup; empty-plan legacy
error precedence; expected MCP schema expansion; and large Reply enum size. Fixes
preserve assertions and compatibility. The schema snapshot changed only the intended
update_issue payload. Boxing the playbook fixed enum size without a lint suppression.

## Graph and test reach

Before edits, Wingbox impact queried workflow, IssueStore, projections, adapters,
phone allowlists, protocol and frontend owners. New files used their existing owner
boundary. Saved raw maps: delivery-impact-before.json, delivery-impact-extra-before.json,
delivery-dispatch-impact-before.json, delivery-adapters-before.json,
delivery-workflow-test-before.json, delivery-phone-tests-before.json,
delivery-schema-impact-before.json, store-delivery-impact-before.json,
store-delivery-tests-impact-before.json and store-delivery-projections-impact-before.json
under .wingbox. These accompany the local handoff, not the product.

| Changed owner/files | Named dependents | Verification |
| --- | --- | --- |
| workflow.rs, delivery.rs, delivery/operations.rs, delivery/validation.rs | store, release, working, board, fields, rows, view, daemon, protocol | pure delivery tests, workflow tests, issues suite, workflow service test |
| issues/store.rs, store_delivery.rs | assignment, release, working, daemon and store/workflow tests | delivery_store_tests, issues suite, real restart test |
| issues/board.rs, release.rs, working.rs, view.rs | daemon issue lists, release and working projections | issues suite and mixed-version store cases |
| protocol.rs, mcp/issues.rs, daemon.rs, daemon/issues.rs, daemon/delivery.rs | MCP, control/admin dispatch, phone boundary | schema snapshot, allowlist tests, real service targeted handoff and refusal checks |
| admin.rs, admin/admin.js, admin/workflow.js, admin/index.html, admin/admin.css | admin page; workflow helper tests | Bun tests, syntax checks, real CDP flow |
| lib.rs | library consumers and integration tests | Cargo checks and workflow integration |

Final commands: WINGBOX_JOBS=1 wingbox build .; wingbox diff_functions 593056e;
wingbox usages src/delivery/operations.rs::apply;
wingbox analyze src/issues/delivery_store_tests. Additional saved usages/analyze outputs
cover domain, store, service and UI tests. Queries used WINGBOX_AUTO_REFRESH=0.
The graph shows apply called by actual domain tests and store, and test modules import
production owners. It does not prove every dynamic JSON dispatch or DOM edge; real
service/browser checks supplement that limitation. HTML/CSS are not indexed. During
stale-graph intervals, named source reads and literal searches confirmed the answers.
No claim of complete static per-function coverage is made.

MCP issue group: five existing tools retained; distinct jobs, consistent naming and
3-15 count each satisfied. Lifecycle retains show/update/move operations; recovery is
admin-only. No new broad tool or broadcast route. Full server tool inventory was not
re-audited.

Modern Web Guidance informed explicit Save and labeled native forms: "DON'T trigger
validation errors ... on every keystroke." Existing page stack retained.

## Limits

Local source and isolated runtime verified. No installed daemon replacement, native
authenticated Codex turn, release publication or production migration performed.
Other Codex runtime issues were prioritized to root, not claimed fixed here. Existing
empty-plan workflow remapping is preserved; configured plans require explicit adoption.
Uncertain or dispatching handoffs never automatically resend across generations.
