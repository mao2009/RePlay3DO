# Verification Report - v0.1.0-alpha.1

Date: 2026-12-22
Host: Frey, Linux x86_64, Rust 1.100.1 stable

## Quality gates

| Gate | Command | Result |
|---|---|---|
| Build | `cargo build --workspace` | PASS |
| Release build | `cargo build --release --workspace` | PASS |
| Tests | `cargo test --workspace` | PASS (32 tests) |
| Format | `cargo fmt --all --check` | PASS |
| Clippy | `cargo clippy --workspace --all-targets` | PASS with non-blocking warnings |
| CLI start | `replay3do --help`, `run`, `inspect`, `verify`, `benchmark` | PASS |
| MCP init | initialize / tools/list / run_frames over stdio | PASS |
| libretro artifact | `libreplay3do_libretro.so`, 25 `retro_*` exports | PASS (build) |
| License check | dependencies' licenses recorded | PASS; project license pending (`BLOCKED_LICENSE`) |
| Copyrighted data | no BIOS/ROM/game/NVRAM/save state in repo | PASS |
| Known issues documented | `KNOWN_ISSUES.md` | PASS |
| Independent review | separate reviewer session | see final report |

## Test inventory

* `replay3do-cpu`: 8 unit tests (data processing, loads/stores, block transfer,
  branch/link, multiply/long multiply, SWI, IRQ return, MRS/MSR banking).
* `replay3do-madam`: 3 unit tests (registers, VDL line render, CCoB walk).
* `replay3do-clio`: 3 unit tests (interrupt mask/clear, timer interrupt, DSP
  window routing).
* `replay3do-dsp`: 2 unit tests (DAC/sample timing, unsupported accounting).
* `replay3do-mcp`: 4 unit tests (initialize/tools, notification, frame limit,
  path sandbox).
* `replay3do-libretro`: 3 unit tests (API version, system info, AV info).
* `replay3do-test`: 9 integration tests (synthetic BIOS overlay boot, ISO,
  CUE/BIN, M3U + swap policies, save-state round trip, corrupt state, ZMD error,
  missing disc, headless run without BIOS/disc).

## Performance

Release build, headless, no BIOS/disc, 300 frames:
`~153 fps` (about 2.5x real time) on this host. This is a synthetic workload;
real game performance is unknown.

## What is not verified

* Real BIOS boot and video (`BLOCKED_ENVIRONMENT`: no BIOS image).
* Commercial game boot and gameplay (`BLOCKED_ENVIRONMENT` + partial devices).
* RetroArch runtime (`BLOCKED_ENVIRONMENT`: `libjack.so.0` missing).
* GUI runtime (`BLOCKED_ENVIRONMENT`: no display).
* Android/Windows/macOS runtime (`BLOCKED_ENVIRONMENT`: no toolchains/devices).

## Analyzer usage

| Analyzer | Version | Interface | Result |
|---|---|---|---|
| documentation-analyzer | 0.1.0 | CLI (`init`, `check`) | PASS: `OK: no diagnostics` after classifying `docs/*.md` as `engineering-notes` in `documentation.contract.json` |
| architecture-analyzer | - | not run | No prebuilt binary in this environment; source is available locally, building it was not in scope |
| knowledge-base | - | not run | No CLI binary available |
| quality-scope-analyzer | - | not run | No prebuilt binary in this environment |
| ui-ux-analyzer | - | not run | No prebuilt binary; GUI runtime is blocked anyway |

Design problems detected: three documents under `docs/` were unclassified by the
documentation contract (DOC010). They were fixed by adding an `engineering-notes`
documentType rather than by moving the files. No analyzer-side defects were
observed. The analyzers that were not run are not reported as having been run.
