# Development Progress

Updated: 2026-12-22 (round 4 - OS boot attempt and license audit)

## Current phase

Round 4 complete for this session. Candidate on `mao2009/bullhead`
(Draft PR #1), awaiting the Owner's next decision.

## Boot investigation (round 4)

| Item | Result |
|---|---|
| Opera Boot | `/tmp/opera-boot.bin`, sha256 `6cbd0664...` (verified again), GPL-2.0-only, external only |
| Reference | isolated `/tmp/opera-ref` copy instrumented with PC and MMIO traces |
| Fixed this round | CLIO power-on status (`0x28 = 1`, `0x400 = 0x80`) observed in the reference |
| MMIO comparison | identical for the first 3,966 MMIO accesses (PC-aligned) |
| First divergence | after the XBUS helper returns: RePlay3DO enters a VCNT delay at PC `0x1a24`, Opera continues at PC `0x254` |
| CD-ROM | 5 commands issued (TEST UNIT READY class), 0 sectors, no DMA |
| OS load | not reached |

## License audit (round 4)

* `docs/license-audit.md`: scope, reference licenses, provenance ledger, Opera
  Boot separation, dependency inventory, Git/artifact audit, findings,
  MIT recommendation (`MIT_ADOPTION_READY_WITH_NOTICES`), limitations and
  license-analyzer feedback.
* `cargo-deny`: third-party licenses pass; only the 11 first-party crates are
  unlicensed pending the Owner decision. Advisories: `bincode` unmaintained,
  `zip` advisories via `zmd-core` (KI-027/KI-028).
* No BIOS, Boot ROM, game data, NVRAM or state in the tree or history.

## Agent usage (round 4)

| Item | Value |
|---|---|
| Launched | 2 (code review, license audit review) |
| Completed | 2 |
| Failed | 0 |
| Max parallel | 2 |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS (77 tests) |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| `cargo-architecture check` | 0 violations (warnings only) |
| `documentation-analyzer check` | OK |
| `knowledge-base validate` | PASS (4 entries) |
| `quality-scope check` | see final report |

## Remaining blockers

1. The first true boot divergence is localized but not yet explained: a return
   path after the XBUS helper leads RePlay3DO into a VCNT delay.
2. CD-ROM data transfer (DMA) has not been driven by boot code.
3. Owner decisions: MIT adoption, merge/tag/release, advisory remediation.

## Elapsed time

About 30 minutes of boot work plus the license audit and review waits.
