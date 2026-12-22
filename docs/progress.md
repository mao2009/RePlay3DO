# Development Progress

Updated: 2026-12-22 (round 7 - CD-ROM state fixes and MIT eligibility audit)

## Current phase

Round 7. Candidate on `mao2009/bullhead` (Draft PR #1).

## CD-ROM corrections (round 7)

| Item | Result |
|---|---|
| CR-01 poll override | Fixed: the post-command assignment now honours the observed read behaviour (poll 0 during reads, 0x10 for pending status responses) |
| CR-02 disc-change residue | FIFOs, partial packet, `pending_sectors`, `current_lba` and poll are cleared on disc change |
| CR-03 new READ | A new READ replaces the unconsumed transfer |
| CR-04 FIFO reset | The partial command packet is cleared too |
| CR-05 response FIFO | Bounded at 32 bytes with an overflow counter |
| CR-06 fixed responses | Marked as observed reference behaviour, not hardware documentation |
| CR-07 tests | Full-sector match, multi-sector, poll transitions, disc change, READ competition, error path, volume id |
| CR-08 ISO volume | Only trailing NUL/space padding is trimmed; interior spaces are kept |
| Boot | Read packets are issued; sector data is still not consumed (poll handshake) |

## MIT eligibility audit (round 7)

Two independent read-only reviews ran in parallel (license, provenance). Result:

* Technical independence: 15 HARDWARE_FACT, 3 GENERIC_PATTERN,
  5 SUSPICIOUS_SIMILARITY, 0 LIKELY_COPY.
* MIT verdict: `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.
* Missing trapexit credit was added to the notices.
* The Opera reference checkout is `ad9d717a`, not the older `ff40046` pin.
* 4DO's own LICENSE is not available locally and is recorded as unverified.

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS (87 tests) |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| Analyzers | see final report |

## Remaining blockers

1. CD-ROM poll handshake after a read packet.
2. OS load and game boot.
3. MIT legal review of the FreeDO/Opera knowledge clause.
4. Owner decisions: license, merge/tag/release, advisories.

## Elapsed time

See the final report.
