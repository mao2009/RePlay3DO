# Development Progress

Updated: 2026-12-22 (session 1)

## Current phase

Phase 11 - release candidate `v0.1.0-alpha.1` assembled; final verification and
independent review in progress.

## Lane status

| Lane | Area | State | Notes |
|---|---|---|---|
| A | License / spec / architecture | Partial | Architecture documented; license pending Owner (`BLOCKED_LICENSE`) |
| B | ARM60 CPU | Done (initial) | ARMv3 interpreter + 8 unit tests |
| C | Memory / bus | Done (initial) | Full memory map, overlay, NVRAM window |
| D | MADAM / graphics | Partial | VDL + basic CEL; scaling/rotation missing |
| E | CLIO / interrupts / timers | Partial | Interrupt pairs, timers, DSP window |
| F | DSP / audio | Partial | DAC + FIFO + timing; instruction semantics missing |
| G | CD-ROM / media / disc swap | Partial | Media formats done; CD-ROM command subset |
| H | BIOS / NVRAM / input / states | Done (initial) | BIOS load path; no BIOS available to verify |
| I | CLI / headless / MCP | Done (initial) | 7 CLI commands, 20 MCP tools |
| J | libretro / Android / cross | Partial | Linux .so builds; Android link blocked (no NDK) |
| K | GUI / packaging | Partial | GUI builds; runtime blocked (no display) |
| L | Tests / comparison / review | Done (initial) | 39 tests pass; one independent read-only review completed; game comparison blocked (no BIOS) |

## Running processes

None (the Android cross-build attempt finished with a link error).

## Completed features

* Workspace, shared Machine API and all 11 crates build (debug + release).
* CPU, bus, MADAM/CLIO/DSP initial devices, media, CLI, MCP, libretro, GUI.
* `cargo test --workspace`: all tests pass.
* CLI smoke tests: run / inspect / verify / benchmark.
* MCP smoke test: initialize, tools/list, run_frames.
* libretro core exports the ABI (25 `retro_*` symbols).

## New defects

See `KNOWN_ISSUES.md` (KI-001..KI-018). No MERGE_BLOCKER class defect known.

## Latest commit

Base `e78b78f` (empty repo). Candidate `2779c9d` was independently reviewed; the review fixes are in the follow-up commit on `mao2009/bullhead` (Draft PR #1).

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings (documented) |
| Android aarch64 libretro | FAILED at link (no NDK) - `BLOCKED_ENVIRONMENT` |

## Game boot progress

| Stage | State |
|---|---|
| 1 Build success | PASS |
| 2 CPU instruction execution | PASS (synthetic BIOS program) |
| 3 BIOS boot | BLOCKED_ENVIRONMENT (no BIOS) |
| 4 BIOS video | BLOCKED_ENVIRONMENT |
| 5 CD-ROM recognition | Partial (command subset implemented, unverified with a real game) |
| 6 Game boot | Not verified |
| 7 Input | Partial (register model) |
| 8 Audio | Partial (DAC path only) |
| 9 Save state | PASS (round-trip test) |
| 10 Disc swap | PASS at the API/unit level; gameplay unverified |
| 11 MCP operation | PASS (smoke test) |
| 12 RetroArch operation | BLOCKED_ENVIRONMENT (RetroArch cannot start) |

## Next work

1. Independent read-only review of the release candidate.
2. Fix review findings classified as MERGE_BLOCKER.
3. Owner: license decision; provide a BIOS for boot verification.
4. Follow-up: DSP instruction semantics, CD-ROM/XBUS accuracy, CEL scaling,
   CHD backend, GUI audio/gamepad.

## Stall time

No single problem exceeded the 30 minute re-evaluation threshold.
