# REQ-053: Damaged Claude session record, requirements detail

Status: approved by master (board #7, requested as #16). Register entry:
[requirements.md](requirements.md) REQ-053.

## Problem

A Claude session record (`~/.claude/sessions/<pid>.json`) can carry bytes
after its JSON object, for example the tail of an earlier, longer version
that a shorter rewrite left behind. `discover_claude`
(`src/discovery/native.rs`) parses it with `serde_json::from_str`, which
refuses trailing characters, so the bridge logs "Ignoring unsupported Claude
session record ... trailing characters" and leaves that session out. The
session can then neither be messaged nor send: its MCP calls fail with
"Cannot identify caller" (`src/mcp.rs` `sender` uses the same discovery).
A record that is not UTF-8 is worse: `read_to_string` fails and the error
stops the whole discovery, not just that record.

## Required behaviour

- B-1 A record is read as bytes. Its first JSON value is parsed; it must be
  an object with the fields discovery needs (`pid`, `sessionId`, `cwd`, with
  the other fields optional as today).
- B-2 Bytes after that value are ignored, whatever they are (JSON, garbage,
  NULs, bytes that are not UTF-8). A tail of whitespace only counts as clean.
- B-3 A record that is empty, cut short, not an object, not valid UTF-8
  inside its first value, or has a missing or wrong-typed field is ignored
  for that discovery; no session and no field ever comes from part of a
  record. One bad record never stops the discovery of the others.
- B-4 A record with a non-whitespace tail logs a warning naming its path and
  the number of bytes ignored; an ignored record logs its path and the
  parser's reason. Each is logged at most once per record file and content
  per process.
- B-5 The bridge never writes, truncates, repairs or deletes a Claude
  session record.

## Acceptance criteria (`/* REQ-053: ... */`)

1. AC-1: A complete record followed by a tail (a JSON fragment, a second
   object, garbage, NULs, non-UTF-8 bytes) yields exactly the session the
   first value describes (id, name, status, kind, cwd, socket).
2. AC-2: A Claude session whose record has such a tail is identified as the
   caller: its MCP `send_message` succeeds, and messages to it are delivered
   as to any live Claude session.
3. AC-3: A record that is empty, cut short, not an object, not UTF-8 inside
   its first value, or missing or mistyping `pid`, `sessionId` or `cwd`
   yields no session and no field from it, and the other sessions are still
   discovered.
4. AC-4: A whitespace-only tail logs nothing; another tail logs one warning
   with the path and the byte count.
5. AC-5: Repeated discoveries of an unchanged damaged or ignored record log
   at most once per process; after its content changes it may log again.
6. AC-6: Discovery leaves the bytes of every record unchanged.
7. AC-7: The tests are a pure unit test of the record parsing in
   `src/discovery/native.rs` (AC-1, AC-3, AC-4) and an integration test with
   a fake Claude home in the `tests/routing.rs` pattern (AC-2, AC-6).

## Trace

No test covers REQ-053 yet; developer-2 builds it (board #7).
