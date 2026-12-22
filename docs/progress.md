# Development Progress

Updated: 2026-12-22 (round 2 - large-scale correction)

## Current phase

Round 2: full review and correction of the initial implementation. The final
candidate is committed on `mao2009/bullhead` (Draft PR #1) and awaiting the
Owner's next decision.

## Round 2 summary

| Area | Result |
|---|---|
| CR-01 DSP | ALU/shifter/flags/operand/control-flow subset implemented; branches and register map remain (KI-001) |
| CR-02 CD-ROM/XBUS | Rewritten: full CDB phase model, real-media TOC, disc ID, status FIFO, tray state |
| CR-03 INQUIRY panic | Fixed (8-byte copy bug) + regression test |
| CR-04 MADAM/CEL | Full-RAM addressing, axis-aligned scaling, per-cel diagnostics |
| CR-05 CLIO | Reset events now reachable, VINT/HCNT/VCNT registers, VDL interrupt wired |
| CR-06 CPU/device sync | One VDL interrupt per field; line-accurate scheduler still missing (KI-006) |
| CR-07 Memory/MMIO | Sub-word MMIO no longer read-modify-writes FIFOs; big-endian lanes fixed |
| CR-08 Save state | CD-ROM/reset/input/ZMD selection saved; bounded decode; validated sizes; atomic media restore |
| CR-09 libretro disk control | replace/add/select/eject/initial image implemented per ABI |
| CR-10 libretro ABI | Callbacks no longer called under the core lock, errors logged, CHD removed from advertised extensions, missing BIOS reported |
| CR-11 CHD | Real sector reads via `chd-rs` (TOC parsing missing) |
| CR-12 ZMD | Multi-media enumeration and selection, restored from save states |

## Lane status

| Lane | Area | State |
|---|---|---|
| A | License / provenance | License pending Owner (`BLOCKED_LICENSE`); references credited |
| B | ARM60 | 26 unit tests, 1 real bug fixed (MLA accumulate register) |
| C | Bus / MMIO | Sub-word endianness and side-effect handling fixed |
| D | MADAM / CEL | Scaling + full-RAM addressing; rotation missing |
| E | CLIO / VDL / IRQ | Reset path and VDL interrupt wired; timing approximate |
| F | DSP / audio | ALU subset; branches/clock unresolved |
| G | CD-ROM / XBUS | Rewritten command model; real TOC; DMA missing |
| H | BIOS / NVRAM / input / state | State hardened; BIOS boot still blocked |
| I | Media / disc swap | CHD backend, ZMD multi-media, swap index semantics |
| J | libretro / CLI / MCP | Disk control and callback safety fixed |
| K | Analyzer-rs | 4 analyzers obtained/run (see verification report) |
| L | Integration / review | 66 tests pass; final independent review completed (1 blocker found and fixed) |

## Running processes

None. Analyzer builds finished in `/tmp/analyzer-target`.

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS (66 tests) |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| Android aarch64 libretro | Link failure (no NDK) - `BLOCKED_ENVIRONMENT` |

## Game boot progress

| Stage | State |
|---|---|
| Build | PASS |
| CPU execution | PASS (synthetic BIOS) |
| BIOS boot | BLOCKED_ENVIRONMENT (no BIOS) |
| CD-ROM recognition | Partial (command subset, real TOC) |
| Game boot | Not verified |
| Disc swap | API verified; gameplay not verified |

## Next work

1. Owner: license decision and a BIOS image for boot verification.
2. If a BIOS becomes available: boot trace, fix the most upstream failure.
3. Conditional DSP branches, line-accurate VDL scheduling, CEL rotation,
   CHD track table, GUI audio/gamepad.

## Stall time

No single problem exceeded the 30 minute re-evaluation threshold.
