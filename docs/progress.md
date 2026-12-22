# Development Progress

Updated: 2026-12-22 (round 5)

## Current phase

Round 5: CD-ROM/XBUS correction and additional code-provenance audit.
Candidate on `mao2009/bullhead` (Draft PR #1).

## Boot investigation (round 5)

| Item | Result |
|---|---|
| Start HEAD | `15646fd` |
| XBUS register direction | Fixed: `0x580` is the FIFO status byte, `0x5C0` is data. Reads and writes now follow the reference layout. |
| CD-ROM commands | 38 issued by frame 1800 (TEST UNIT READY polling) |
| Sector reads | 0 |
| XBUS DMA | not triggered |
| OS load | not reached |
| First XBUS register divergence | poll `0x540` at PC `0x484`: reference `0x10`, ours `0x80`; reference status FIFO `0x82` |

The remaining gap is the CD-ROM device state machine (poll/status semantics),
which would need a faithful model of the drive phases.

## License audit (round 5)

* Additional audit sections: per-subsystem provenance comparison, audit target
  record, FreeDO commercial-condition classification, five packages without
  license files, and the ZMD/zip advisory assessment
  (`docs/license-audit.md` §11-12).
* `zip` 2.6.1 via `zmd-core` is affected by six advisories; patched versions
  are `>= 9.0.0` / `>= 9.0.5`. The vulnerable APIs are archive extraction, not
  RePlay3DO's bounded read path. Untrusted ZMD processing stays restricted.
* MIT remains the recommended direction; verdict stays
  `PROVENANCE_REVIEW_REQUIRED` until the FreeDO knowledge question is resolved.
* `docs/analysis-framework.md` records what can be shared with future
  RePlaySS/RePlayPSX/compatible-BIOS work and what is 3DO specific.

## Agent usage (round 5)

| Item | Value |
|---|---|
| Launched | 2 (code review, license review) |
| Completed | 2 |
| Failed | 0 |
| Max parallel | 2 |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS (79 tests) |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| `cargo-architecture check` | 0 violations (warnings only) |
| `documentation-analyzer check` | OK |
| `knowledge-base validate` | PASS (4 entries) |
| `quality-scope check` | see final report |

## Remaining blockers

1. CD-ROM drive phase model (poll/status) so the Boot ROM can read sectors.
2. XBUS DMA has not been driven by boot code.
3. Owner decisions: MIT adoption, merge/tag/release, advisory remediation.

## Elapsed time

About 25 minutes of work plus 5 minutes of review waiting.
