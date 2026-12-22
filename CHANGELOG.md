# Changelog

All notable changes to RePlay3DO are documented here.

## [0.1.0-alpha.1] - 2026-12-22

First alpha release candidate. This is a platform milestone, not a playable
emulator.

### Added

* Rust workspace with 11 crates and a shared `Machine` core.
* ARM60 (ARMv3) interpreter: data processing, multiplies, swaps,
  halfword/signed transfers, single/block transfers, branches, MRS/MSR,
  SWI/exceptions, banked registers and big-endian memory.
* 3DO system bus with DRAM/VRAM, BIOS ROM overlay, NVRAM, SPORT, MADAM, CLIO,
  ANVIL ROM alias and the XBUS CD-ROM window.
* MADAM register file, VDL display walker (16 bpp direct and 8 bpp CLUT),
  framebuffer and a basic CCoB CEL blitter.
* CLIO interrupt pairs, timers and DSP memory/control window.
* DSP memories, DAC and 44.1 kHz sample timing with unsupported-instruction
  accounting.
* Optical media layer: CUE/BIN, ISO, M3U, ZMD (`zmd-core`), multi-disc manager
  and selectable disc-swap policies (auto-reset default, no-reset,
  manual-reset).
* BIOS loading/identification, NVRAM persistence and versioned save states.
* Headless CLI: `run`, `inspect`, `screenshot`, `benchmark`, `debug`,
  `verify`, `mcp` with JSON output, exit codes and timeouts.
* MCP stdio server with 20 tools, path sandboxing, bounded runs and
  debug-only memory writes.
* libretro core (video/audio/input, save states, memory interface, disk
  control, core options, BIOS search).
* Minimal minifb GUI with an in-window disc browser.
* Integration tests for BIOS overlay boot, media, disk swap policy and save
  state round trips.
* Documentation set (README EN/JA, architecture, build, MCP, compatibility,
  known issues, third-party notices).

### Known issues

See [KNOWN_ISSUES.md](../KNOWN_ISSUES.md). Highlights: DSP instruction
semantics, CHD, CEL scaling, CD-ROM completeness; BIOS boot and game boot are
`BLOCKED_ENVIRONMENT` (no BIOS available).

### Not included

* No BIOS, font ROM, game data, NVRAM or save states.
* No finalized project license (pending Owner decision).
