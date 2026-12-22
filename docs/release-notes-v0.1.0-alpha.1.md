# RePlay3DO v0.1.0-alpha.1 - Release Notes

**Status: early alpha.** Compatibility and accuracy are not guaranteed.

This is the first RePlay3DO release candidate: a working Pure Rust 3DO
emulation platform with one shared core driving a CLI, an MCP server, a
libretro core and a minimal GUI.

## Highlights

* ARM60 (ARMv3) interpreter with exceptions, banked registers and big-endian
  memory.
* Complete 3DO memory map with the ROM overlay boot behaviour.
* Initial MADAM (VDL display + CEL blitter), CLIO (interrupts/timers/DSP window)
  and DSP (DAC/timing) device models.
* CUE/BIN, ISO, M3U and ZMD media, multi-disc management and three disc-swap
  policies (auto-reset default).
* BIOS loading, NVRAM persistence and versioned save states.
* Headless CLI, 20-tool MCP server, libretro core and minifb GUI.
* 32 automated tests.

## Artifacts

| Artifact | Path |
|---|---|
| Source | this repository |
| Linux CLI | `target/release/replay3do` |
| MCP server | `target/release/replay3do` (`mcp` subcommand) |
| Linux libretro core | `target/release/libreplay3do_libretro.so` |
| Minimal GUI | `target/release/replay3do-gui` |
| Android arm64 core | not built (`BLOCKED_ENVIRONMENT`: no NDK) |
| Windows/macOS | not built (`BLOCKED_ENVIRONMENT`: no toolchain) |

## Not verified

No 3DO BIOS is available in this environment, so BIOS boot, BIOS video and
commercial game boot are **not verified**. RetroArch, the GUI and Android were
also not run (`BLOCKED_ENVIRONMENT`). See `COMPATIBILITY.md` and
`KNOWN_ISSUES.md`.

## Requirements

* Rust stable (1.85+) to build.
* A user-supplied 3DO BIOS and disc images for any real boot attempt.
* Nothing copyrighted is included.

## License

Pending Owner decision - see `LICENSE-NOTES.md`. Do not redistribute yet.

## Reproduce

```sh
cargo build --release --workspace
cargo test --workspace
./target/release/replay3do verify --json
./target/release/replay3do benchmark --frames 300
```
