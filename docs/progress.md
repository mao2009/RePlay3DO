# Development Progress

Updated: 2026-12-22 (round 3 - boot attempt and mid-scale correction)

## Current phase

Round 3 complete for this session: boot investigation with the real Opera Boot
ROM, cycle-model and VDL/DMA corrections, CR-R2 fixes, analyzer run, final
review. The candidate is on `mao2009/bullhead` (Draft PR #1).

## Boot investigation

| Item | Result |
|---|---|
| Opera Boot | `/tmp/opera-boot.bin`, 131072 bytes, md5 `ad43f7905ba53da48c0b8d9643fb8cec`, sha256 `6cbd0664...` (matches the embedded header), GPL-2.0-only, from `trapexit/opera-boot` |
| Other copies | `/tmp/opera-boot-1m.bin` (zero padded to 1 MiB), symlinks in `/tmp/pdswap*_work/system`; no BIOS in the RetroArch system directories |
| Nature | a standalone Boot ROM, not HLE. Opera embeds it compressed in `opera_boot.h` and runs it as the BIOS |
| Reference | the Opera harness (`opera-test-harness` + `opera_libretro.so` in the rorqual worktree) still runs |
| RePlay3DO | boots the ROM, initializes the stack/CLIO/VDL counters, but does not reach CD-ROM/OS load within a 2400-frame run |
| Opera reference | by frame 600 its RAM contains the 3DO OS (Portfolio): strings `Sherry`, `Operator`, `CD001` in its save state |

First divergence found and fixed: MADAM `MSYSBITS` (memory size) was 0, so the
boot ROM built its stack pointer at `0xFFFF0000` instead of the top of DRAM.
Second correction: ROM instruction fetch now costs 17 ARM cycles (Opera models
ROM at 35/2), bringing the instruction rate to ~12.2k/frame vs Opera's ~11.8k.
Remaining divergence: RePlay3DO stays in ROM delay/fill loops while Opera
reaches the DRAM XBUS/CD routines and loads the OS. Root cause not yet
isolated; the differential method (instrumented Opera copy in `/tmp`,
PC-set comparison, save-state RAM comparison) is documented in
`docs/verification.md` for the next round.

## Lane status

| Lane | Area | State |
|---|---|---|
| A | Opera Boot investigation | Done |
| B | ARM60 / bus | MLA bug fixed in round 2; 26 tests |
| C | CD-ROM / XBUS / in-disc OS | CD-ROM CDB model improved; XBUS DMA path added; OS load not reached |
| D | MADAM / CEL / VDL | MSYSBITS fix; line counters; scaling |
| E | CLIO / IRQ / DMA | VDL line IRQ, reset path, XBUS DMA |
| F | DSP | ALU subset (round 2); clock open question |
| G | Media / ZMD / CHD | CHD backend, ZMD multi-media (round 2) |
| H | CLI / MCP / libretro | MCP peek path, sandbox confinement |
| I | Analyzer / knowledge | 4 analyzers run; knowledge base entries added |
| J | Game boot / diff verification | Not reached; Opera reference proven to load OS |
| K | Integration / regression | 77 tests pass |
| L | Independent review | Final round-3 review |

## Agent usage

| Item | Value |
|---|---|
| Launched | 1 (independent reviewer) |
| Completed | 1 |
| Failed | 0 |
| Max parallel | 1 |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS (77 tests) |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| Android aarch64 libretro | Link failure (no NDK) - `BLOCKED_ENVIRONMENT` |

## Remaining blockers

1. Boot: identify the first real divergence between RePlay3DO and Opera after
   the ROM init (differential trace/state comparison).
2. Owner: license decision; a BIOS is no longer strictly required for local
   verification, but the Opera Boot ROM must not be committed.
3. RetroArch, GUI and Android runtimes are unavailable in this environment.

## Elapsed time

About 75 minutes for round 3, including analyzer builds and review waits.
