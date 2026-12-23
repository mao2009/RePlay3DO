# Development Progress

Updated: 2026-12-22 (round 14)

## Current phase

Round 10: Boot ROM now loads and starts the in-disc 3DO OS. Candidate on
`mao2009/bullhead` (Draft PR #1).

## Round 14 results

Documentation and audit round at HEAD `a93a109`; no source change.

| Item | Result |
|---|---|
| License audit re-verification | `docs/license-audit.md` §16.6 added: open provenance items re-checked against the code at `a93a109` |
| Stale READ_ID text | Corrected: §16.1 said `0x83` was unsupported; `cdrom.rs` now implements it with the reference-observed persona |
| Stale locations | `SHIFT_TABLE`, CLIP constants, CLIO CSTAT, ROM fetch cost and MADAM line table paths/lines recorded at HEAD |
| License state | No LICENSE file and no `license` field in any of the 11 crates; still an Owner decision |
| Dependency inventory | No dependency incompatible with MIT distribution (closest: `r-efi` with MIT elected) |
| Contribution rules | `CONTRIBUTING.md` and `DCO` (Developer Certificate of Origin 1.1) added |
| MIT verdict | Unchanged: `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; MIT eligibility is not resolved |

Still open: DSP shifter/ALU/CLIP/feedback, CLIO CSTAT composition, ROM fetch
cost, MADAM line table, CD fixed responses and READ_ID persona provenance,
the AI-assisted provenance limitation, the FreeDO/Opera knowledge-clause legal
review, and the Owner's license decision.

## Round 10 results

| Item | Result |
|---|---|
| First divergence cause | CD-ROM poll returned 0 during a READ transfer (the 0x530 branch is `BLNE`, Z-flag only, not a signed `BLT`) |
| CD-ROM poll | Reports data-ready/status-ready; Boot ROM drains real sectors |
| CD-ROM FIFO width | Byte-wide for 32/16-bit reads (guest drain loop is `LDR` + `STRB`) |
| Sectors consumed | 137 by frame 1200, 0 XBUS DMA |
| OS load | In-disc OS (`Sherry`/`Operator`/`FileSystem`) present in RAM; control transfer to DRAM confirmed |
| CPU stall | Early-OS FIQ loop fixed (CLIO timer layout, VINT0/VINT1 bits); CPU now runs the OS |
| `0x83` READ_ID | Not the first-divergence cause (refuted), but the OS now issues it and it remains unsupported |
| Game boot | Not reached |
| RetroArch | Core loads and runs 600 frames under RetroArch 1.22.2 (headless Xvfb/llvmpipe) |
| Similarity v2 | 0 whole-file flags, 1 local flag (0.649, normalization false positive), fixtures 6/8 expected, 0 false positives |

## Round 9 results

| Item | Result |
|---|---|
| Poll register | Split into control (power-on 0x80, clear-on-write) and response-pending state |
| Zero command | Returns the observed 0x82 response |
| Divergence method | Aligned instruction windows after the fifth command packet |
| First divergence | 35,143 instructions after the packet: reference branches at PC 0x530 on a driver state variable; RePlay3DO falls through |
| CD commands | 8 by frame 1200 |
| Sector consumption | 0 |
| OS load | not reached |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |

## Remaining blockers

1. CD-ROM response stream: the driver state differs after the read packet.
2. OS load and game boot.
3. Legal review of the FreeDO/Opera knowledge clause.
4. Owner decisions: license, merge/tag/release, advisories.

## Elapsed time

See the final report.
