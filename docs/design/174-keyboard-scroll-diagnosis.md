# Issue #174 / Release #180: keyboard scroll diagnosis

Release goal: improve delivery diagnostics and regression coverage. The
investigation compares the original CI evidence with released source
`3d55bfc5210791ba6fa79c81872d0d6535886f69`; it makes no behavior change.

## Original failure

GitHub Actions run `46933322204`, UI job `143648042497`, reports head revision
`811b9801994bdca87070f4a670fc689fb2fd8893`. Its `qa-report` artifact has
report SHA256 `29fa5aabbf5563d9d2be8cfba1b86bb4c992eec6d1fe90e13146ee2aefc06a17`.
The report records `issues-layout.table` failing after `900 detail open` with
`timed out waiting for keyboard horizontal scroll (last: false)`, with no
page console errors. The retained UI log SHA256 is
`f139ed71b2cdffc44c4289bc5aed65cd090dfa7eb81cf54b0b42f47c4f919e25`.

The original screenshot is 1440 by 900, SHA256
`3603d71993c2b2ac495ff02b8e1337e27bb2bf92017d20a7f997d3fddd694f86`.
At that revision `qa/domains/issues-layout.ts:72-74` restores the viewport in
`finally` before the outer runner captures the failure. It does not show the
900px failure state. Neither that screenshot nor the report records focus,
event cancellation, or scroll geometry at the point of failure.

## Current source and observations

The action checks the table overflows, sets `scrollLeft` to zero, focuses
the scroll region, verifies focus, dispatches ArrowRight down/up through CDP,
and waits for positive `scrollLeft` (`qa/domains/issues-layout.ts:31-53`).
`qa/framework/page.ts:81-96` polls for up to 10 seconds. The region has
`overflow-x: auto` (`src/admin/admin.css:111`), and list refresh avoids
replacing unchanged table contents (`src/admin/issues-list.js:199-220`).
These observations identify the tested path, not the reason the event did
not produce a positive scroll value in the original run.

One current-revision headless run, with Bun 1.4.5 and Chrome 158.0.8127.90,
passed 1/1 at 1440, 1100, and 900 pixels. At 900 with detail open it measured
`scrollWidth=840`, `clientWidth=227`, and it verified keyboard scrolling,
close restoration, and the filter. Report SHA256:
`da06e883b651198685a3fe0f5dc88431a88d29eace4eb938e37b9e5b92b326bc`.
A single successful run does not establish that the earlier failure is fixed.

The existing capture regression was run once and passed 1/1, seven
assertions. It deliberately cancels a keydown at 900px; this is a controlled
failure, not a reproduction of the CI cause. It verified a 900x900 failure
image, focused `issues-table`, `scrollLeft=0`, `scrollWidth=840`,
`clientWidth=227`, and restored viewport. A second controlled run used a
temporary copy of that test with one additional `copyFileSync` before
cleanup to retain the image; no test assertion or product source changed.
That run passed 1/1, seven assertions. The retained image SHA256 is
`bfc87b81438d5768a481f609393849592462483066c11435db1744024a2626d4`.

## Conclusion and next evidence

The original failure is real; its immediate cause remains unknown. Focus can
change or input can be canceled after the initial focus check, and browser
scroll behavior can vary, but the original artifact does not distinguish
these possibilities. There is no source-backed basis for a product or test
fix yet. Keep the existing assertions and capture the 900px screenshot plus
focus, geometry and key-event details on a future actual failure. Do not treat
the controlled cancellation or a passing retry as proof of the CI cause.

Evidence is in the isolated checkout's `.scratch/issue-174-evidence/`:
original downloaded artifact and UI log, `current.log`, the current report,
`capture-test.log`, `controlled-capture.log`, and `controlled-900.png`.
Commands: `gh run download 46933322204 --repo aileron-tech/session-bridge
--name qa-report`, `gh run view ... --job 143648042497 --log`,
`QA_DRIVER=cdp SB_BIN=<released-compatible binary> bun qa/run.ts
issues-layout.table`, and `bun test qa/domains/issues-layout.test.ts` with the
same driver and binary. The binary was the unchanged 0.8.7 bridge built in
the #93 checkout (SHA256
`55b58279d83169b24cdd5772f8d013e0bd6e9bd4f575bc2056d44d96f16761f1`).
All browser and bridge instances were test-harness-owned and cleaned up.

Wingbox `analyze qa/domains/issues-layout`, `grep_functions keyboard`,
`grep_functions issues-table`, `grep_functions ArrowRight`, and
`analyze src/admin/issues-list` identified the code path and its dependents.
The graph used the clean #88 checkout at the same released base for these
unchanged files. Literal HTML/CSS and error strings were checked with `rg`.
