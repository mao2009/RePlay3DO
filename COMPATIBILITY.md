# Compatibility

RePlay3DO `v0.1.0-alpha.1` is an early alpha. This document separates what was
actually verified from what is expected but unverified.

## Verified in this environment

| Item | Evidence |
|---|---|
| Workspace builds (debug + release) | `cargo build --workspace` |
| Unit tests (CPU, MADAM, CLIO, DSP, core/CD-ROM, MCP, libretro) | `cargo test --workspace` (87 tests) |
| Integration tests (BIOS overlay boot, media, save states) | `crates/replay3do-test` |
| CLI starts and runs headless | `replay3do run/verify/benchmark` |
| MCP initialize + tools/list + run_frames | stdio smoke test |
| libretro core builds and exports the ABI | `libreplay3do_libretro.so`, 25 `retro_*` symbols |
| Performance (release, this host) | ~153 fps for the headless test workload |

## Boot status (round 5)

Using the local Opera Boot ROM (not bundled) RePlay3DO loads and executes the
real Boot ROM, but does not yet load the in-disc 3DO OS. The Opera reference
emulator does load the OS from the same disc by frame 600 (its RAM contains
Portfolio strings and `CD001`). No game boot is claimed.

| Stage | RePlay3DO | Opera reference |
|---|---|---|
| Boot ROM runs | yes | yes |
| Hardware init | partial | yes |
| CD-ROM commands | 352 by frame 600 (packet protocol); read packets issued | yes |
| In-disc OS loaded | no | yes (frame 600) |
| Game start | no | verified in earlier sessions |

## Not verified

| Item | Status | Reason |
|---|---|---|
| Real 3DO BIOS boot | `BLOCKED_ENVIRONMENT` | No BIOS image available in this environment |
| BIOS video output | `BLOCKED_ENVIRONMENT` | No BIOS |
| Game boot (Psychic Detective, D no Shokutaku) | `BLOCKED_ENVIRONMENT` | No BIOS, and CD-ROM emulation is partial |
| Full disc 1->2->3->1 swap gameplay | `BLOCKED_ENVIRONMENT` | Needs BIOS + a long play session |
| RetroArch runtime | `BLOCKED_ENVIRONMENT` | RetroArch fails to start (`libjack.so.0` missing) |
| GUI runtime | `BLOCKED_ENVIRONMENT` | No display server |
| Android arm64 libretro build | `BLOCKED_ENVIRONMENT` | No Android NDK in this environment |
| Windows/macOS builds | `BLOCKED_ENVIRONMENT` | No cross toolchain |

Nothing above is reported as working.

## Disc formats

| Format | State |
|---|---|
| CUE/BIN (Mode 1/2352, Mode 2/2352, 2048) | Implemented |
| ISO (2048) | Implemented |
| M3U playlists | Implemented |
| ZMD (via `zmd-core`) | Multi-media enumeration and selection implemented |
| CHD (CD images) | Implemented via `chd-rs`; not verified with a real CHD |

## Disc swap policy

The API supports `auto-reset`, `no-reset` and `manual-reset`; reinserting the
same disc never resets.

The default is `auto-reset`, based on the existing Opera verification of
Psychic Detective:

* Disc 1->2, 2->3 and 3->1 succeeded with an automatic reset,
* progress continued from NVRAM after the reset,
* 5DO's no-reset swap stalled at Disc 1->2.

This is **not** a claim that auto-reset is correct for every 3DO title, and no
title-specific hacks are used. RePlay3DO reproduces neither result yet - the
policy is a selectable emulator behaviour, not a verified game result.

## Controllers

The SPORT serial protocol is approximated by a simple register model. Exact
shift-register timing is a known issue.

## Audio

The DSP executes an ALU/shifter/flags/operand/control-flow subset and the DAC
produces PCM samples from its registers. Conditional branches and the exact
register mapping are missing (KI-001), and the DAC cadence assumes an
unconfirmed clock domain (KI-020), so audio from real software is not expected
to be correct yet.
