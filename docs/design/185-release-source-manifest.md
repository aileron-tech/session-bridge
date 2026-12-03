# Issue #185 / Release #182: provisional 0.8.9 source manifest

Base: `873a46f045ca1ca865e333b8dde0d4652811bb93` (0.8.8). The corrected #108 revision has independent acceptance; the candidate remains provisional until candidate checks and release review complete. No publication or installation is authorized by this manifest.

## Source blobs

The source chains are #90 `575bba6` -> `2532a01`; #184 `3bfd622` -> `d1f206a` -> `c1c1e49` on top of #90; #103 `d9df079` from the base; and #108 `1caa839` -> `3c8a845` from the base. The following 15 staged files match the named revisions byte-for-byte; hashes are Git blob IDs.

| Source revision | File | Git blob |
| --- | --- | --- |
| `2532a01` | `docs/design/90-owned-fd-probe.py` | `e7078204f8b3647d0a89a660b8323a6a8e3abb37` |
| `2532a01` | `docs/design/90-socket-inheritance-diagnosis.md` | `33b6201d04f5fb373503615296e0a346852b7505` |
| `c1c1e49` | `docs/design/184-macos-child-descriptor-isolation.md` | `560c1f02392f691c61bbbf1b0fb3584ec7e1793d` |
| `d9df079` | `docs/design/103-requirements-suite-profile.md` | `cf19daa02ee8bdf92a8cc52c413a6a6d28e6aabe` |
| `3c8a845` | `docs/design/108-codex-qa-harness.md` | `902ac8a0a434d563dc5d75f171d595959d3ccbf9` |
| `3c8a845` | `qa/domains/index.ts` | `c3348fbacebeac63bbfba1183a0820e475f8497c` |
| `3c8a845` | `qa/domains/remote-codex.ts` | `1c82849fc2e8de3196fe1af8736d02452fab4501` |
| `3c8a845` | `qa/framework/codex-appserver.test.ts` | `a5cd82cedbb028e1345cf7e3619e7c557823035a` |
| `3c8a845` | `qa/framework/codex-appserver.ts` | `3d71afcc72b82bbe7492d03b853dd4d7d3940dc3` |
| `3c8a845` | `qa/framework/codex-fixtures.test.ts` | `ea714ff028154b51accbd58a5d20c2bdfc3dacab` |
| `3c8a845` | `qa/framework/codex-fixtures/codex-hold` | `599563d5b197272ef3dd944db2f5bd8a66a96d7c` |
| `3c8a845` | `qa/framework/codex-fixtures/codex.c` | `613263e9736f20d7feba9bca71599b73d262fcb6` |
| `3c8a845` | `qa/framework/codex-fixtures/mcp_session.py` | `c5e3936ea798a8becab437f2f2c37e1fdb1778d6` |
| `3c8a845` | `qa/framework/codex-fixtures/plain/codex` | `42d76a4cf208de843588fe801dd3fcb1b1a06b41` |
| `3c8a845` | `qa/framework/codex-fixtures/shim/codex` | `6d9b5b9cbb375eee81037b6e69ca3ccc9f3d94fb` |

`LOG.md` preserves the 0.8.8 base and the final appended byte sequences from `c1c1e49`, `d9df079` and `3c8a845` exactly once each. The two conflicts when applying #103 and #108 were append-only and resolved by preserving both sides; no #90 entry was duplicated. The #108 correction preserves the independent 1caa839 failure and evidence. `Cargo.toml` and the package entry in `Cargo.lock` change only version 0.8.8 to 0.8.9. The 0.8.9 changelog section is empty because this cut contains investigations, a design and test infrastructure, not user-facing behavior changes.

## Evidence and limits

- #90 establishes a possible macOS descriptor inheritance ordering and verifies socket-object semantics with an owned-process probe; a bridge race or production incident was not reproduced.
- #184 is an independently reviewed design and feasibility plan, not an implemented descriptor-isolation fix; native and both-architecture behavior remain open.
- #103 records an 11/11 source-bound requirements run and a fixture comparison; the historical cross-tree slowdown and original compiler provenance remain unverified.
- #108 author checks and recovered-source hashes are in `docs/design/108-codex-qa-harness.md`. Independent review accepted 3c8a845 after 3/3 corrected targeted tests and retained its earlier 1/1 parent CDP run; no real Codex or hosted CI claim follows. An independent run against 1caa839 failed a fixture JSON read; that failure remains recorded.
- During #108, a Bun command unexpectedly touched the parent home package manifest, lockfile and installed packages. The added manifest dependency was removed; the prior lockfile and installed-package state cannot be verified. Evidence: `/Users/alexeus/aileron/session-bridge/.scratch/issue-108-types/incident.txt`. No home package state is used as candidate dependency evidence.

## Candidate checks

On the isolated candidate with the 0.8.9 Cargo metadata, `cargo build --locked`
passed; the locally built x86_64 macOS binary SHA-256 is
`36a564d9d5b5822da71183ea166776e069805a86ce982a7f09aa7800f191c16b`.
`cargo metadata --locked --no-deps` reports session-bridge 0.8.9. Against that
binary, `bun test qa/framework/codex-appserver.test.ts
qa/framework/codex-fixtures.test.ts` passed 6/6 (30 assertions), and
`QA_DRIVER=cdp SB_BIN=<candidate binary> bun qa/run.ts remoteCodex.lifecycle`
passed 1/1 in 13.1 s with no console errors. The retained report SHA-256 is
`219727478d8ae485a9924373b8675ab24ceb589f0e38fbe616f76766a25cbadf`, under
`.scratch/issue-185-evidence` at the shared workspace root. Strict TypeScript
checking of the new files, `cargo fmt --check` and
`cargo clippy --workspace -- -D warnings` passed. These are local candidate
checks; they are not hosted CI or installed-release evidence.

## Planned installed check after an authorized release

Once the release workflow has attached the correct platform artifacts and SHA256SUMS, verify hashes and that the previous version discovers 0.8.9. Using the exact integrated source checkout, a macOS host with Bun, Chrome, `cc` and `lsof`, an installed 0.8.9 binary and an empty evidence directory, run:

```sh
QA_DRIVER=cdp SB_BIN="/absolute/path/to/installed/session-bridge" QA_OUT="/absolute/path/to/empty/evidence" bun qa/run.ts remoteCodex.lifecycle
```

Record the installed binary hash, command, report, cleanup and results. The scenario starts its own bridge and stand-ins; it is not evidence that a real Codex installation connected. No installed check, hosted CI, freeze or publication has been performed by this preparation.
