# Development Progress

Updated: 2026-12-23 (round 15)

## Current phase

Round 10: Boot ROM now loads and starts the in-disc 3DO OS. Candidate on
`mao2009/bullhead` (Draft PR #1).

## Round 15 results (in progress)

Round 15 runs from `c4c1e2b` on `mao2009/bullhead-r15` (Draft PR #1 target).

| Item | Result |
|---|---|
| ZMD | `zmd-core` 0.1.0 -> 0.2.0; `zip` 2.6.1 -> 9.7.3; RUSTSEC-2026-0548 no longer in the tree. The MODE1/2048 cooked-sector offset test still passes and a new two-media archive test covers disc selection. |
| Save states | `bincode` 1.3.3 -> `postcard` 1.2.0 (RUSTSEC-2025-0141 cleared), `STATE_VERSION` 4, bounded decode with truncation/trailing/oversized/crafted-length tests. |
| Advisories | `cargo deny check`: advisories ok, bans ok, sources ok. `licenses` still fails only for the eleven first-party crates without a `license` field (Owner decision). |
| DSP provenance | Shifter selector, CLIP direction, feedback composition and ALU decode re-derived; shift amounts, CLIP guard, feedback layout and ALU code map remain interoperability data. |
| CLIO provenance | CSTAT write handler restated field by field with a table-driven test; behaviour checked for all 65,536 old/written byte pairs. |
| MADAM provenance | VDL modulo width decode documented and derived where possible; wide-mode widths remain interoperability data. |
| Kernel diagnostics | Writes to MADAM `ID` are captured as the OS kernel debug stream and exposed in the CLI JSON (`diag`), which makes OS boot messages visible. |
| PC trace | The trace ring now evicts, so `--trace-pc` is bounded by its limit instead of growing without bound. |
| Frontend | RetroArch 1.22.2 loads the release core; Psychic Detective Disc 1 renders its boot splash at 2400 frames (960x720 screenshot, 98.27% non-black). D no Shokutaku Disc 1 stays on the boot/OS screen. |
| Boot status | Before the round-15 CD fix the OS retried the shell launch 20 times and hung in `give up` (53 CD commands). The XBUS poll register is now one shared latch that powers on as `0x0F` (matching the FiveDo reference trace), the drive FIFO window is not gated by the selected device, and `0x02`/`0x85`/`0x09` are answered: the OS now passes the give-up loop, reaches the drive-init sequence and issues 78 CD commands. The next blocker is a wait after the `0x80` data-path-check sequence. Game boot is still not reached; FiveDo boots the same BIOS/disc further. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.7. |

## Round 14 results

Round 14 ran large parallel development at HEAD `6e5ee23` on
`mao2009/bullhead` (Draft PR #1).

| Item | Result |
|---|---|
| XBUS device gating | The CD-ROM answers only for XBUS device 0; device `0x0F` is the controller with its own poll/status/READ_ID path; other devices are absent. Before this the OS device table held 14 phantom drives (the reference holds only device 0). |
| R-01 / R-02 | One documented CD status-byte rule; `0x82`/`0x00` replay the last command status; explicit media presence; media-change raise/clear unified. |
| R-03 | Per-CEL work budget covers perspective texels and scanline rows, not only drawn pixels. |
| R-05 | `d-a.out` / `pd-diag.out` run logs removed and ignored. |
| R-06 | DSP registers decode only in the low 1 KiB window; semaphore handshake modelled. |
| R-07 | CD sub-word byte lanes; width-independent XBUS DMA trigger; short DMA no longer padded with zeros and no longer claims completion. |
| Security | Save-state media paths confined to the allowed root; MCP memory-tool address truncation rejected; ZMD MODE1/2048 sector shift fixed; CEL denial-of-service bounded. |
| CPU | ARMv3 halfword-store encodings trap as undefined; spec-derived differential and semantics tests. |
| MADAM/VDL | Colors-only control word, 5-bit palette window, background channel truncation, CCoB video-memory bound. |
| Libretro | Clamped video dimensions, negotiated pixel format, joypad mapping, audio remainder, FFI guards. |
| License | `CONTRIBUTING.md` + `DCO` added; provenance ledger updated. No LICENSE file and no `license` field remains an Owner decision; verdict unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`. |
| Tests | `cargo test --workspace`: 351 passed, 0 failed. |
| Frontend | RetroArch 1.22.2 loads the release core and runs 1200 frames of Psychic Detective Disc 1 (exit 0, non-black output). |
| Independent review | 0 MERGE_BLOCKER; 3 MEDIUM and 5 MINOR findings, MEDIUMs fixed with tests. |

Boot status: the OS boots, shows the disc banner, reads 137 sectors of the
in-disc OS and then stops. The reference at the same point continues with
`0x02/0x8B/0x8C/0x8D/0x85/0x09` and streams the game in 24-sector reads;
RePlay3DO instead repeats `READ_ID`/last-status polls and never loads
`LaunchMe`. The next blocker is the OS wait on XBUS device-1 status after the
OS image load.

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
