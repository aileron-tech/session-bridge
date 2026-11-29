# REQ-015 A-1 and REQ-036 A-1: discovery under load, and the phone trust hint (#78)

Status: root's decisions (2026-11-29), from architect-1's #78 investigation;
target the 0.6.5 hotfix. Build: developer-2. Review: architect-1. QA: qa-3.
Register entries: [requirements.md](requirements.md) REQ-015 and REQ-036.
Part C of the investigation, no discovery inside the event loop, is a
separate 0.8.0 card and is not part of this amendment.

The user reported: "a session sometimes cannot be reached remotely".

## Evidence (daemon.stderr.log, the ~3,700 lines since 0.6.x)

- 516 "Session discovery failed; retained pending work: ps timed out";
- 296 "... Codex discovery timed out";
- 1,302 "Client request failed: Broken pipe";
- 13 "Phone TLS handshake ... CertificateUnknown", all from one address;
- 5 "Too many open files" and 4 "No space left on device" (environment).

## Cause

A discovery round was all-or-nothing:
- a `ps` timeout in the Codex state probe aborted the whole round;
- so did an `lsof` timeout in the Codex scan, which also dropped the Claude
  results already read.
The live list then kept its old state, so a session started meanwhile was
listed nowhere and could not be reached. Its own calls then ran discovery
inside the event loop and blocked other requests past the clients' 30 s
limit.

## REQ-015 A-1: discovery keeps what it knows

- D-1 Per-agent results: a discovery round gives each agent's sessions
  independently. Claude's sessions (from their session records) are applied
  on every round that reads them, whatever happened to the Codex probes.
- D-2 A failed Codex state probe (`ps`: timeout or error) keeps the previous
  Codex state and the last Codex sessions, keeping only those whose process
  is still alive (as between scans). No scan runs that round.
- D-3 A failed Codex scan (`lsof`: timeout or error) keeps the last Codex
  sessions, alive-filtered, and is due again on the next round. A failure
  of the Claude read keeps the last Claude sessions in the same way.
- D-4 The Codex scan reads only the Codex processes found by the state
  probe (`lsof -nP -a -p <pid,...> -Fpn`), not every open file of the user;
  with no Codex process it does not run, and the Codex sessions are none.
- D-5 Logging: a probe failure is logged once per distinct text, with the
  agent and what was kept ("Codex scan failed: <why>; keeping 3 Codex
  sessions from the last scan"), and once when it recovers; not on every
  round.
- D-6 No change to delivery rules: a session kept from an earlier scan is
  live for delivery only while its process is alive (REQ-038 unchanged).

## REQ-036 A-1: the phone trust hint

- T-1 The phone listener counts TLS handshakes that fail with the phone's
  `CertificateUnknown` (or `BadCertificate`, `UnknownCA`) alert, per source
  address.
- T-2 When one address fails 3 times within 10 minutes, the admin page's
  Phones tab shows, until a handshake from that address succeeds or the
  user dismisses it: "A phone at <address> does not trust this laptop's
  certificate. Install the profile again (Phones > Download profile), or
  switch the phone to no-certificate mode." The address is shown as text;
  nothing is sent to the phone.
- T-3 The count lives in memory only; at most 32 addresses are tracked,
  the oldest dropped first. A successful handshake from an address clears
  it.
- T-4 Only the admin page shows the hint; the phone, the control socket and
  MCP get nothing new.

## Acceptance criteria (`/* REQ-015: A-1 AC-n ... */`, `/* REQ-036: A-1 AC-n ... */`)

REQ-015 A-1:
1. AC-1 (pure): with the Codex state probe failing, a round returns the
   previous Codex sessions (alive only) and the Claude sessions read now; a
   Claude session started since the last round is listed.
2. AC-2 (pure): with the Codex scan failing, a round returns the last Codex
   sessions (alive only) and the Claude sessions read now, and the next
   round scans again.
3. AC-3: the Codex scan's command names only the Codex pids from the state
   probe; with no Codex pid it does not run (fake command runner or a
   stand-in `lsof` that records its arguments).
4. AC-4: a repeated identical failure logs once; a different text logs
   again; a recovery logs once.
5. AC-5 (daemon, stand-in sessions): while the Codex probes time out, a
   newly started Claude session appears in `list_sessions` within one
   discovery round, and a message to it is delivered.

REQ-036 A-1:
6. AC-6 (pure): the counter shows the hint at the third failure within 10
   minutes for one address, not for failures spread over a longer time,
   not for other alerts; a success clears it; at most 32 addresses.
7. AC-7: the Phones tab shows the hint text with the address as text; the
   phone allowlists and the control socket get no new call.
