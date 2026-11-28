# REQ-047: Phone pairing without certificates, requirements detail

Status: spec locked; D-1..D-5 and D-7 confirmed by master (D-3 is the
user's own choice per phone, at the point of use); D-6 and D-8 are
architect-1's. Tracked as #9. Register entry:
[requirements.md](requirements.md) REQ-047. Changes REQ-036 (phone access).

## Problem

REQ-036 secures the phone app with TLS under a per-bridge root that the phone
must trust once (an iOS profile, or the root over plain HTTP checked against a
fingerprint). Installing a profile is the hard step for users. The user asked
for pairing by a one-time code in a QR code with a simple key scheme, and no
certificate install.

## Scope (v1)

- A "No certificate" phone mode, the default for new setups.
- Certificate mode kept as "Certificate (strongest)", opt-in, unchanged.
- Pairing by QR one-time code with key confirmation; signed, replay-protected,
  end-to-end encrypted requests and replies.
- A narrower phone allowlist in no-certificate mode.

Out of scope v1: Windows (as REQ-036), phones outside the local subnet, a
native phone app, carrying pairings across modes.

## What exists (REQ-036, source)

- `src/phone/web/phone.js:38`: the phone key is a WebCrypto ECDSA P-256 key
  made with `extractable: false`, kept in IndexedDB; requests are signed with
  `crypto.subtle`. Plain HTTP has no `crypto.subtle` (`phone.js:544` already
  refuses a non-secure context).
- `src/phone/allow.rs` `phone_allowed`: the phone allowlist, an exhaustive
  match over `Request`, no catch-all.
- `src/phone/replay.rs`: `client_id` repeat handling for sends (10 minutes).
- `src/phone/model.rs:419`: sessions 15 minutes idle, 12 hours at most.
- Pairing code today: 80 bits, 120 s, one guess.

## Requirements by part

Mode
- M-1 Admin page only (never the control socket or a phone) chooses "No
  certificate" or "Certificate (strongest)".
- M-2 Default "No certificate" when the bridge has no phone settings and no
  paired phone. An upgraded bridge with phone access on or any paired phone
  keeps certificate mode (no silent downgrade).
- M-3 Changing the mode asks for confirmation, unpairs every phone and ends
  their sessions (the phone's browser storage is per origin, so a pairing
  cannot carry over).

Serving (no-certificate mode)
- S-1 Plain HTTP on one port; sources: private IPv4 on a local subnet only;
  `Host` must name the laptop (a current LAN address or `sb-<label>.local`).
- S-2 The page, its script, and the crypto library are served by the bridge
  from its own executable; no other host is contacted by the page.
- S-3 The crypto library is vendored at a pinned version with its SHA-256
  recorded in the repo; the build fails when the vendored files differ.

Pairing
- P-1 The admin page shows a QR code of
  `http://<lan-address>:<port>/pair#c=<code>&k=<fingerprint>` and the code
  and fingerprint as text. The code has at least 128 bits from the OS random
  source, is single use, valid 120 s, and burnt by one failed confirmation.
- P-2 The fragment is read by the page's script and never sent in a request.
- P-3 The phone makes its key pair with `crypto.getRandomValues` as its
  random source, fetches the bridge's public key, and stops with an error when
  its fingerprint differs from the QR's.
- P-4 Key confirmation: each side sends a MAC, keyed from the code, over both
  public keys and a pairing transcript; the code itself is never sent; a
  wrong MAC burns the code and pins nothing.
- P-4a A pairing start (P1) may be repeated before the phone confirms (P2),
  for a phone that reloads the page; the last start's transcript counts.
  Someone without the code can only make the real phone's confirmation fail,
  which burns the code (AC-6): a denial of service, never a pairing, since
  nothing is pinned. Tested by `src/phone/plain/pairing_tests.rs`
  `a_repeated_start_replaces_the_transcript`; no acceptance criterion
  changes.
- P-5 After both MACs verify, the bridge holds the phone pending; the user
  accepts it on the laptop (as REQ-036: desktop notification, the phone's
  fingerprint shown, at most 5 phones). Only then is the phone's key pinned.

Sessions and requests
- R-1 A session opens through an ephemeral key exchange whose messages are
  signed by the phone's and the bridge's pinned keys; the session keys are
  derived from it and dropped when the session ends.
- R-2 Every request carries the session, a counter increasing by one, and a
  signature by the phone key over the whole request; every reply carries the
  same counter and a signature by the bridge key.
- R-3 Request and reply bodies are encrypted with an AEAD under the session
  keys (separate keys per direction).
- R-4 Refused, with nothing done: a bad signature, a bad AEAD tag, a counter
  not greater than the last accepted one, an unknown or ended session, a
  request from another source address than the session's while it is open.
- R-5 Sessions: 15 minutes idle, 2 hours at most (REQ-036 keeps 12 hours for
  certificate mode). A pairing expires 30 days after it was accepted.
- R-6 A session opened from an address this phone has not used before shows
  a desktop notification "phone <name> signed in from <address>".
- R-7 `client_id` handling (REQ-036) applies unchanged.

Allowlist (no-certificate mode)
- A-1 Allowed: list sessions, read chat and channel messages, read channels,
  projects, waiting counts, roles and schedules.
- A-2 Sending as the user (direct and channel) is off per phone by default
  and turned on on the admin page for that phone (D-3).
- A-3 Never: saving or deleting a role or schedule, assigning a role, and
  everything REQ-036 forbids. The allowlist is a separate exhaustive match
  (no catch-all), so a new request needs a decision for both modes.

Disclosure
- X-1 The admin page shows the residual risk (below) before phone access is
  turned on in this mode, and "No certificate mode" while it is on; the phone
  app shows "No certificate mode" in its header.
- X-2 The README says that an upgraded bridge stays in certificate mode
  until the user switches to no-certificate mode on the admin page's Peers
  tab, where phone access is set.

## Residual risk (written into the admin page)

The phone app's script arrives over plain HTTP each time the page loads.

- Passive observer on the network: learns nothing of codes, keys or
  messages; sees that a phone talks to the laptop, when, and how much.
- Active attacker on the same network, rewriting one page load, during
  pairing or at any later visit: runs their script in the phone's page. It
  reads the code, and the phone's private key (a pure-JS key is readable by
  the page's script for later use; today's non-extractable WebCrypto key can
  only be used while the page is open), and everything the page shows or the
  user types. With the key it acts as that phone within its allowlist from
  anywhere on the subnet until the phone is unpaired or the pairing expires.
- An attacker who rewrites the pairing page can pair their own key and fake
  the fingerprint the phone shows, so comparing fingerprints when the user
  accepts the phone does not catch an active attacker; only certificate mode
  does.
- Plain HTTP allows no service worker, so injected code does not persist past
  the page load it rewrote; a stolen key does, until unpairing or the 30-day
  expiry.
- With sending on, that attacker writes to agents as the user. Agents treat
  the user's words as instructions (never as approval), and a session that
  runs without native approvals (bypass, don't ask) acts on them without a
  prompt. This is the largest risk of the mode.
- The new-address notification (R-6) and the pairing expiry (R-5) shorten,
  not close, this window. Unpairing on the admin page ends it.
- Certificate mode has none of this after the one-time profile install,
  because the script then arrives over TLS under the pinned root.

## Acceptance criteria

Mode (admin e2e, daemon tests):

1. AC-1: A fresh bridge offers "No certificate" selected; a bridge with a
   paired phone upgraded to this version stays in certificate mode.
2. AC-2: The mode is changed only from the admin page; the control socket and
   a phone get the change refused.
3. AC-3: A mode change without confirmation does nothing; confirmed, it
   unpairs every phone and their next request is refused.

Serving:

4. AC-4: In no-certificate mode, a request from a non-private source, from
   another subnet, or with a `Host` not naming the laptop is refused; the
   HTTPS port of REQ-036 is not listening.
5. AC-5: The served page and scripts reference no other host (static check of
   the served HTML and JS); the vendored library's hashes match the recorded
   ones (build check).

Pairing (protocol tests against the bridge; a headless browser for the page):

6. AC-6: The code has at least 128 bits (length check of the encoding) and
   is accepted once; a second use, a use after 120 s, or a use after one wrong
   MAC is refused.
7. AC-7: No request during pairing contains the code (captured traffic).
8. AC-8: A bridge key that does not match the QR fingerprint stops pairing on
   the phone with an error and pins nothing.
9. AC-9: A wrong phone MAC and a wrong bridge MAC each stop pairing and pin
   nothing; the user's accept is needed before the phone key is pinned.
10. AC-10: A sixth phone is refused.

Sessions and requests:

11. AC-11: A replayed request (same counter), a request with a lower counter,
    a modified body (AEAD tag), a request signed by another key, and a
    request on an ended session are each refused and do nothing.
12. AC-12: A reply whose signature or tag is changed in transit is rejected
    by the phone app with an error, not shown.
13. AC-13: Request and reply bodies on the wire do not contain message text
    sent or read (captured traffic, known plaintext).
14. AC-14: A session ends after 15 minutes idle and after 2 hours; a pairing
    older than 30 days cannot open a session.
15. AC-15: A session from a new source address shows the notification once
    per new address.

Allowlist:

16. AC-16: In no-certificate mode, every `Request` variant has a decision
    (compile-time exhaustive); role and schedule edits are refused; sends are
    refused until sending is turned on for that phone, then allowed.
17. AC-17: Certificate mode's allowlist and behaviour are unchanged (the
    existing REQ-036 tests pass unmodified).

Disclosure:

18. AC-18: Turning phone access on in this mode shows the risk text first;
    the admin page and the phone header show "No certificate mode".

## Decisions (confirmed as recommended; D-6, D-8 by architect-1)

- D-1 Default mode. Recommend "No certificate" for new setups only, as the
  user asked; never switch an existing certificate setup.
- D-2 Mode change. Recommend: unpair all phones (pairings cannot carry over
  between origins; keeping inactive pairings adds state for no use).
- D-3 Sending as the user in this mode. Recommend: off per phone by default,
  turned on per phone on the admin page with the risk named. Reason: the
  attack in the residual-risk section turns into commands to agents that may
  run without approvals. Alternative: sending on by default (convenient,
  larger risk); master asked only to remove role and schedule edits.
- D-4 Session and pairing lifetimes. Recommend 15 minutes idle, 2 hours
  maximum, pairing 30 days. Alternative: keep REQ-036's 12 hours and no
  pairing expiry.
- D-5 Origin stability. The phone's key lives in browser storage per origin
  (`http://<address>:<port>`); a new laptop address means a new origin and a
  new pairing. Recommend the QR use the LAN address (works on every phone)
  and say on the phone app that a changed laptop address needs pairing
  again. Alternative: `sb-<label>.local`, stable but not resolved by every
  phone (REQ-036 keeps it optional).
- D-6 Library and primitives (decided by architect-1): `@noble/curves`,
  `@noble/hashes`, `@noble/ciphers`, each pinned at exactly 2.3.0, MIT.
  Ed25519 long-term keys, X25519 ephemeral exchange, HKDF and HMAC-SHA256,
  ChaCha20-Poly1305 with a counter nonce and per-direction keys; the bridge
  side uses `ring` (no new Rust dependency). Audit status as reported by
  architect-1 (not checked by requirements): curves 2.3.0 audited by Trail
  of Bits (Aug 2026); hashes and ciphers independently audited only at 1.0.0
  (Cure53), with the authors' own self-audits since, so the pinned 2.3.0 of
  hashes and ciphers has no independent audit.
- D-7 Bridge source check (R-4: a session bound to its source address).
  Recommend yes; a phone moving between access points re-opens a session.
- D-8 One port (decided by architect-1): 47822, REQ-036's plain-HTTP port;
  47821 is not listening in this mode (AC-4).

## Trace

No test covers REQ-047 yet. Planned:

| AC | Test (to write, annotated `/* REQ-047: ... */`) |
|---|---|
| AC-1..AC-3 | daemon tests on mode settings; admin e2e |
| AC-4..AC-5 | `tests/phone.rs`; a build check of vendored hashes |
| AC-6..AC-15 | protocol tests in `tests/phone.rs` with a test phone client (as `qa/framework/phone.ts`) |
| AC-16..AC-17 | unit tests next to `src/phone/allow_tests.rs`; existing REQ-036 tests unchanged |
| AC-18 | `qa/domains/phone.ts`, headless |
