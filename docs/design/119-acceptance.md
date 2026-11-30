Issue #119 acceptance scenarios
==============================

REQ-059. These cases exercise the bridge boundary and persisted state, not
merely the shape of the reducer's output.

1. Project isolation. Open projects A and B without configuration. Both show
   today's default. On A's configuration page, add a stage and guarded edge,
   save and reload. A retains the override; B and a new C retain the default.
2. Dependency progress. Configure three implementation checks: unit, lint, and
   acceptance (depends on unit). Fail unit with product evidence. lint remains
   ready; acceptance cannot start. Passing lint does not make the issue pass.
3. Environment failure. Start unit then report an environment blocker before
   assertions. Preserve the attempt and error. lint can run. A retry explicitly
   starts a new attempt and cannot manufacture a PASS from the failed attempt.
4. Approval hold. Block unit for approval. Owner changes source revision.
   unit remains held, start/complete/retry refuse, lint remains available.
   Restart the daemon and repeat. Only an admin release with the current
   version and note clears the hold, once; an identical stale request refuses.
5. Adoption. Change configuration while an issue has passing evidence and a
   held step. Old evidence remains attached to its old configuration/revision.
   Explicit admin adoption invalidates results and preserves the hold. A plan
   omitting that held step is refused until explicit release, with no writes.
6. Concurrent workers. Two callers read playbook version N and attempt to
   claim the same step. Exactly one commits; the other gets a conflict. A
   different caller cannot complete the first caller's running attempt.
7. Restart. Start a step, restart the daemon, and read it. It is still running
   with the same actor/revision; no process or command is launched or resent.
   Explicit recovery records the interrupted attempt before retrying.
8. Stage guard. Try an ordinary forward issue move with required checks
   incomplete. It refuses naming those checks. A declared rejection/fix or
   cancellation remains available. Required skipped checks do not count as
   PASS. Existing role, owner, WIP and evidence guards still apply.
9. Release guard. Freeze a release with an issue whose required check failed.
   Attempt publication: release and all linked issues remain unchanged. Pass
   all required checks on the exact revision and retry through normal guards.
10. Exports. Verify playbook.json and events.jsonl agree with the authoritative
    database version. Remove/corrupt exports and regenerate. Force export I/O
    failure after a committed mutation: return a visible warning and committed
    version; no duplicated event. No export is loaded as authority.
11. SVG editor. Select a block by pointer and keyboard, edit its properties,
    connect two stages, edit a guard, remove a connection, save, reload. Errors
    name the invalid block/edge; markup in labels renders as text. Saved SVG
    contains the current diagram. Config JSON and diagram stay equivalent.
12. Boundary refusals. Session/phone/control requests cannot save policy,
    adopt a plan or release approval. Another project's session cannot update
    the issue. Unknown fields, wrong types, cycles and unknown dependencies
    refuse without writes. Actor/project/time come from trusted context.
13. Direct handoff. Complete developer step and verify exactly one message to
    its assigned reviewer, none to project peers or a channel. The message
    names issue/step/configuration/source/generation. A wrong or stale recipient
    cannot claim. Missing target is a routing blocker, never a broadcast.
14. Handoff recovery. Crash before dispatch: the pending intent survives and
    can dispatch once. Crash/lost reply after dispatching: mark uncertain and
    never resend automatically. Delivered receipt alone leaves the step ready,
    not passed. An independent addressed branch still progresses.
15. Late result. Actor starts A, admin interrupts it, then the same actor starts
    B. Completing A with fresh aggregate CAS still refuses its old attempt token;
    B remains running. A result from an old source revision also refuses.
16. Mixed snapshots. Old issue has an open active stage absent from the new
    project workflow. It still participates in publication and WIP checks by
    its snapshot. One failed linked guard leaves the whole publication intact.
17. Acceptance destination. Required steps with no release marker refuse
    configuration validation. Empty and optional-only plans still support the
    existing no-release workflow and explicit cancellation remains available.
