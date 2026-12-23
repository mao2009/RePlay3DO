# D-lane handoff to the integration Supervisor

Updated for round 21 D. This document lists what the integration Supervisor
may rely on and what it must re-verify. It does not grant any approval.

## Accepted D state

| Repo | Branch | HEAD | PR |
| --- | --- | --- | --- |
| RePlay3DO | `mao2009/r19-d-quality` | `8e93dab` | #8 |
| license-analyzer-rs | `mao2009/r19-d-quality` | `b8ee92c` | #7 (stacked on #6) |

- The analyzer used for the gate is `license-analyzer` 0.1.0 from `b8ee92c`,
  release profile, binary SHA-256
  `3d9855ce611232c7411936cb6e50f5688a1ff1958ee32509576f08ddd4289c32`.
- The RePlay3DO baseline (`docs/license-analysis/baseline.json`) is schema 3,
  fingerprint version 2, and every approval is `pending`.
- Integration verification branch: `mao2009/r20-integration-verify` (A+B+C+D,
  documentation conflicts resolved to D). It is a verification artifact, not a
  merge candidate.

## Commit families

- Fingerprint/identity/approval: `22dee24`, `f6c5edd` (RePlay3DO), plus the
  analyzer commits in #7.
- Build provenance: `3435b43`, `b8ee92c` (analyzer); gate manifest enforcement
  in RePlay3DO #8.
- Save state / MCP: `fb4973e`, `e4b2cbc` (RePlay3DO).
- Fuzz seeds and targets: `fb4973e` (RePlay3DO), analyzer fuzz targets in #7.

## Known conflict candidates

`crates/replay3do-core/src/machine.rs`, `crates/replay3do-core/src/savestate.rs`,
`crates/replay3do-mcp/src/lib.rs`, `MCP.md`, `docs/progress.md`,
`docs/license-audit.md`, `docs/license-analysis/baseline.json`,
`scripts/license_gate.py`, `Cargo.lock`, `fuzz/` targets.

Do not discard a lane's work while resolving a conflict. `progress.md` and the
license audit are documentation: merge both texts, keep both rounds' records.

## Conditions the integration must preserve

1. **SaveState**: B's v5 layout, shared frame anchor, CD request id and C's CD
   pacing/DMA/AudioFIQ must be integrated with D's restore atomicity rule:
   validate everything, then mutate the machine; a failed restore changes
   nothing. `media_selection` is an index inside the selected disc and is never
   compared with `media_paths.len()`. One version number must not describe two
   incompatible layouts; an unsupported old format is rejected explicitly.
2. **Trace schema**: keep D's identity/fingerprint fields; do not renumber
   existing diagnostic ids.
3. **MCP security**: keep the descriptor verification for `load_state`, the
   bounded read (reject, do not truncate), and the documented residual races.
   Do not enable external exposure.
4. **License gate**: it must keep failing while LIC024 is unapproved and no
   contract exists. A passing gate is not a goal; a correct gate is.
5. **Build provenance**: the gate accepts only a binary matching a verified
   manifest (commit, clean HEAD before/after, profile, artifact SHA-256, stamp).

## Required regression after integration

- `cargo test --workspace` in RePlay3DO and license-analyzer-rs.
- SaveState: round-trip, invalid header/version/oversize, media index/selection,
  ejected and multi-disc, failed restore leaves state unchanged.
- ZMD multi-media selection.
- MCP smoke and path-confinement tests.
- `scripts/test_license_gate.py` and the license gate (expected FAIL with 8
  failures until Owner decisions).
- `scripts/verify-build-provenance.sh` and
  `scripts/build-provenance.py verify <manifest>`.
- libretro release build and serialize/unserialize.
- `cargo deny check` in both repos.

## Owner decisions still open

LICENSE text and project license declaration, crate `license` fields / LIC024
approval, contract activation, CI trust-boundary permissions, MCP external
exposure, merge order, tags and release.

## Next steps

1. Integration Supervisor merges the PR stack in the order #6 -> #7 -> RePlay3DO
   integration PR, re-running the regression list at each step.
2. Resolve SaveState v5/v4 compatibility with B and C before freezing.
3. Keep D in maintenance/audit mode; new D work is limited to bugs, security,
   license/dependency audit, integration support and release gates.
