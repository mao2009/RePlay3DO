# RePlay3DO

A Pure Rust 3DO emulator - **early alpha** (`v0.1.0-alpha.1`).

RePlay3DO is an emulation platform, not a finished emulator. It provides an
ARM60 (ARMv3) interpreter, a 3DO bus and memory map, MADAM/CLIO/DSP device
models, optical media handling, a headless CLI, an MCP server, a libretro core
and a minimal desktop GUI, all built around one shared Rust core.

> **Alpha warning:** compatibility and emulation accuracy are **not**
> guaranteed. The DSP instruction set, scaled/rotated CELs, CHD and several
> CD-ROM paths are partial. No commercial game has been verified to boot in
> this build.

## Status

| Area | State |
|---|---|
| ARM60 CPU interpreter (ARMv3) | Implemented, unit tested |
| Bus, memory map, ROM overlay, DMA-free MMIO | Implemented |
| MADAM registers, VDL display, CEL blitter with scaling | Partial |
| CLIO interrupts, timers, DSP window | Partial |
| DSP instruction execution | ALU subset + DAC (branches/register map partial) |
| CUE/BIN, ISO, M3U, ZMD | Implemented |
| CHD | Implemented via `chd-rs` (TOC parsing missing) |
| CD-ROM 3DO packet protocol, media-derived TOC | Partial |
| BIOS loading/identification | Implemented (BIOS not bundled) |
| NVRAM, save states | Implemented |
| CLI / MCP / libretro / GUI | Implemented (see limitations) |

## Quick start

```sh
cargo build --release
./target/release/replay3do --help
```

You must supply your own 3DO BIOS and disc images. Nothing copyrighted is
bundled.

```sh
# Headless run
replay3do run --bios /path/to/panafz10.bin --disc game.cue --frames 600

# Inspect a disc
replay3do inspect game.cue

# Verification suite (JSON)
replay3do verify --bios panafz10.bin --disc game.cue --json

# MCP server over stdio
replay3do mcp --bios panafz10.bin --disc game.cue
```

Disc swap policies (`--swap-policy auto-reset|no-reset|manual-reset`) are
selectable everywhere; `auto-reset` is the default based on Opera's Psychic
Detective verification (see `COMPATIBILITY.md`).

## Documentation

* [ARCHITECTURE.md](ARCHITECTURE.md) - crate layout, machine model, memory map
* [BUILD.md](BUILD.md) - build, test and cross-compilation
* [MCP.md](MCP.md) - MCP tools and safety rules
* [COMPATIBILITY.md](COMPATIBILITY.md) - what is verified and what is not
* [KNOWN_ISSUES.md](KNOWN_ISSUES.md) - known defects
* [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) - dependencies and credits
* [CHANGELOG.md](CHANGELOG.md) - release history
* [LICENSE-NOTES.md](LICENSE-NOTES.md) - license status (pending Owner decision)
* [docs/progress.md](docs/progress.md) - development progress log

## License

No open-source license has been selected yet; the license is pending an Owner
decision. See `LICENSE-NOTES.md`. Do not redistribute this code until that
decision is recorded.

## Credits

Hardware behaviour was researched using public 3DO documentation and by
studying the publicly available Opera/FreeDO emulator sources as a
specification reference. No Opera/FreeDO code was copied into this project.
Opera/FreeDO are credited here because their license requires full credit for
knowledge obtained by studying their sources. See `THIRD_PARTY_NOTICES.md`.
