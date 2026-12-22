# Development Progress

Updated: 2026-12-22 (round 8 - full-code comparison and MIT eligibility)

## Current phase

Round 8. Candidate on `mao2009/bullhead` (Draft PR #1).

## Round 8 results

| Item | Result |
|---|---|
| Local similarity comparator | `scripts/code-similarity.py` (token n-grams, C vs Rust) |
| Files compared | 27/27 Rust sources (10,103 lines) against 23 C reference files |
| Flagged (structure >= 0.30) | 1 (`replay3do-cpu/src/lib.rs`, raw 0.000, generic declarations - dismissed after review) |
| Highest raw similarity | 0.019 |
| LIKELY_COPY | 0 |
| 4DO license | Mirror cloned; no LICENSE file; FreeDO headers only -> unverified (`LEGAL_REVIEW_REQUIRED`) |
| license-analyzer-rs | Repository exists but contains only a LICENSE; not usable, not used |
| CD-ROM fixes | Disc-change clears leadout/id/error; read error is distinguishable from zero data |
| MIT verdict | `MIT_ADOPTION_PENDING_LEGAL_REVIEW` |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| Analyzers | see final report |

## Remaining blockers

1. CD-ROM poll handshake and sector consumption.
2. OS load and game boot.
3. Legal review of the FreeDO/Opera knowledge clause.
4. Owner decisions: license, merge/tag/release, advisories.

## Elapsed time

See the final report.
