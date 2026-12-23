# Changelog

All notable changes to RePlay3DO are documented here.

## [Unreleased] - Round 23 B

### Added

* Unified frame clock serviced by every execution API, with frame progress
  persisted in save state v5.
* Task and trace-session identity on SWI frames, non-LIFO frame matching and
  separated frame/return statistics.
* Device-level CD semantic events (request/completion/media/reset
  generations) and explicit trace units.

### Fixed

* Frame progress is validated with checked arithmetic before restore.
* A non-LIFO SWI return no longer discards other tasks' pending frames.
* PC/mode-only SWI matches are reported as context-unverified.
* File disassembly and AIF parsing read only the requested range.
* A halted CPU no longer completes a frame.

### Changed

* Save-state version 5; version 4 states are explicitly rejected with an
  explanation.
* `ReadComplete` CD event renamed `fifo_drained` to match its meaning.

## [Unreleased] - Round 22 B

### Added

* Save state v5 keeps partial-frame progress; v4 states still load at a
  frame boundary.
* Common SWI frame model with task/session identity hooks and pairing
  outcome counters.
* `swi_unmatched` and `module_entry_executed` events; CD trace fields carry
  explicit units and request/completion/media/reset generations.

### Fixed

* A same-base module replacement is checked against all other regions and
  committed atomically.
* The active CD READ keeps its request id across later commands, and
  unchanged interrupt levels no longer produce events.
* `TraceBuffer::drain` moves events out, so a forgotten iterator cannot
  corrupt byte accounting.

## [Unreleased] - Round 21 B

### Fixed

* Stepping no longer skips breakpoints, module detection or value watches;
  the starting breakpoint is ignored once and the step budget survives other
  stops.
* A mid-frame debugger stop keeps the frame budget, so resuming is
  deterministic and no frame is counted twice or lost.
* `TraceBuffer::drain` keeps the retained-byte accounting consistent.
* Module regions are replaced, unloaded and invalidated on reset/state
  restore; scanned and verified modules are distinguished.
* Instruction traces never pair a stale instruction word with a new PC after
  an exception delivery.
* File disassembly/AIF parsing read only the requested range, and file offset
  is separate from load address.

### Added

* Device-level CD/XBUS semantic events with request ids (`cd_trace`).
* `module_unload` events, instruction-record byte budget, SWI discard
  classification.

## [Unreleased] - Round 20 B

### Fixed

* Differential comparison now returns typed errors for I/O failures, invalid
  UTF-8 and over-long lines instead of treating them as EOF.
* SWI call/return pairing requires the caller mode and return address to
  match; ambiguous returns and reset-abandoned frames are reported, not
  force-paired.
* AIF detection no longer misses modules whose entry point lies outside the
  declared image size (operamath), and rejects wrapping, truncated,
  overlapping or duplicate headers.
* Disassembly validates the whole requested range (alignment, overflow,
  address-space limit, count) and never touches device state.

### Added

* Typed canonical values (integer, float, string, boolean, null, array,
  object) and strict/partial/uncomparable match classification.
* Retained-byte memory budget, per-event size cap and registration caps.
* Reset, disc, NVRAM, CD status, XBUS select, SWI discard and write-trace
  events.
* `--write-trace`, `--value-register`, `--value-registers-only`,
  `--dump-addr`, and MCP `debugger_run_until`.

## [Unreleased] - Round 19 B

### Added

* `replay3do-trace`, a reusable analysis crate: rich trace event model,
  bounded ring buffers and filters, instruction-trace normalization for 5DO
  and RePlay3DO, ARMv3 disassembler, AIF header parser, streaming differential
  comparison and the BiosDevKit Trace Event v1 projection.
* CPU event log for exception entry/return, SWI numbers and mode changes
  (bounded, off by default for standalone CPU users).
* Machine debugger: structured event tracing (SWI call/return pairing,
  IRQ/FIQ with CLIO cause, MMIO, DMA, CD commands, module load/entry), PC
  breakpoints with conditions, memory watchpoints, value watches, bounded
  stepping, banked register view, memory map and exception stops.
* CLI: `trace`, `trace-diff`, `disasm`, `aif` commands and extended `debug`
  options.
* MCP: `debugger_*` tools for pause/resume/step, breakpoints, watchpoints,
  registers, memory map, disassembly, trace start/stop/query and event
  retrieval.
* `docs/debugging.md` and `docs/trace-api.md`.

### Fixed

* `run_frames` over MCP stops when the debugger pauses the machine instead of
  counting frames that never executed.

## [Unreleased] - Round 17

### Fixed

* XBUS interrupt request is device-level again (the MMIO window only selects
  the register view); the controller queue is part of the same line.
* `POLL_RESET` clears every CD condition bit, FIFOs, a half packet, pending
  sectors and controller state, not just the error bit.
* Save-state durability is explicit: a directory-sync failure after the atomic
  rename reports `DurabilityUnknown` instead of implying the old state.

### Added

* `scripts/license_gate.py` with report/gate/baseline/diff modes, JSON
  validation and a recorded baseline.
* `fuzz/` cargo-fuzz target for save-state decoding.

## [Unreleased] - Round 16

### Fixed

* XBUS windows are per device: the drive answers through slot 0, the
  controller through `0x0F`, and unpopulated slots read an open bus (condition
  bits high, status/data `0xFF`) with writes discarded. This removes the
  fifteen-fold replay of one CD response that kept the OS in its probe loop.
* One-byte `ABORT (0x08)` executes immediately instead of consuming the next
  six command bytes; `ABORT`/`FLUSH` answer with the 31-byte padded status.
  The boot now completes FileSystem startup and runs the first XBUS DMA
  transfers.
* Save-state decoding validates every device's invariants (ARM pc/mode,
  MADAM sizes/VDL/width, CLIO counters, DSP phase/pc, CD-ROM FIFO/packet/
  pending-sector bounds) plus media index, input selection and swap policy.
* Save states reject a payload whose internal version disagrees with the
  header, are written atomically through an exclusive temp file (a symlink at
  the destination is replaced, not followed), and are read through one handle
  with a hard 64 MiB limit.
* CD-ROM controller responses assert the interrupt line like the poll
  register, the controller reply queue is bounded, and a disc change preserves
  bus-level controller state while clearing drive state.
* MADAM: a zero VDL line width no longer underflows the frame-buffer address
  increment, and scanline addressing uses wrapping arithmetic.

### Added

* license-analyzer-rs v0.1.0 integration (`scripts/license-analyze.sh`,
  evidence in `docs/license-analysis/`, results in `docs/license-audit.md`
  16.8).
* `cpu_undefined` / `cpu_coprocessor` in the JSON diagnostics.

## [Unreleased] - Round 10

### Fixed

* XBUS CD-ROM FIFO is byte-wide: 32/16-bit reads of the data register pop one
  byte, matching the guest drain loop (`LDR` + `STRB`). The in-disc 3DO OS now
  loads into RAM and receives control.
* CD-ROM poll reports data-ready (`POLDT`) and status-ready (`POLST`) during a
  READ transfer instead of returning 0; the Boot ROM consumes real sectors.
* CD-ROM disc-change and successful-read error state clearing; atomic
  whole-or-nothing response FIFO; poll control bits preserved on read.
* CLIO timer register layout (count/reload stride 8, control nibbles at
  0x200/0x208, odd-timer INT0 mapping) and VINT0/VINT1 interrupt bits; the
  early-OS FIQ handler no longer loops forever.
* XBUS DMA: channel-scoped acknowledge, completion on zero-word transfers,
  RAM-window bounds, done bit and FIQ 29.
* ARMv3 exception entry/exit, abort hooks, undefined/coprocessor handling,
  register-shifted load/store offset decode.

### Added

* CD-ROM interrupt delivered from CLIO INT0 bit 2 to the ARM FIQ input.
* Line-accurate VDL walker, VINT gating and CEL transparency/overlay modes in
  MADAM.
* Similarity comparator v2 (local windows, number mode, cross-language,
  reproducibility JSON) with a self-authored fixture suite.
* Headless RetroArch runner script; the libretro core was verified loading and
  running under RetroArch 1.22.2.

### Changed

* The FreeDO-derived `0xBADACCE5` unmapped-read sentinel is replaced by a
  documented RePlay3DO open-bus convention plus unmapped-read counters.
* Save-state format version bumped to 2 (MADAM VDL state).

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

### Round 2 corrections (same version, development branch)

* CPU: fixed MLA accumulating the wrong register; corrected SBC/RSC carry-in
  and flag updates without the S bit; 26 CPU tests.
* Bus/MMIO: big-endian sub-word lanes; byte/halfword writes no longer
  read-modify-write FIFOs.
* MADAM/CEL: full 3 MiB RAM addressing, axis-aligned nearest-neighbour
  scaling, PLUT and packed PRE0 handling, VDL line rendering from full RAM.
* CLIO: reachable reset events, VINT/HCNT/VCNT registers, VDL interrupt.
* DSP: ALU operations, shifter subset, flags, operand fetch/writeback and
  basic control flow.
* CD-ROM: SCSI CDB phase model, media-derived TOC, ISO disc ID, status FIFO,
  tray state, interrupt pending; fixed the INQUIRY buffer overflow.
* Media: CHD backend via `chd-rs`; ZMD multi-media selection; track-to-file
  CUE association and checked offsets; Mode 2 Form 2 payloads.
* Save states: include CD-ROM, reset request, input and ZMD selection; bounded
  and validated decoding; media reopened before any state is replaced.
* libretro: disk control replace/add/select/eject/initial image, callbacks
  outside the lock, logged frame errors, honest extension list and BIOS
  message.
* Analyzer-rs: architecture/documentation/knowledge-base/quality-scope
  contracts added and run.

### Round 3 (boot attempt, same version)

* Found and used the real Opera Boot ROM (`trapexit/opera-boot`, GPL-2.0-only)
  for local verification; it is not committed.
* Fixed MADAM `MSYSBITS` memory-size reporting, which corrupted the boot stack.
* Added region-based instruction fetch cost (17 cycles from ROM), matching the
  reference instruction rate.
* Added live VCNT/HCNT scanline counters and the VINT compare interrupt.
* Added the XBUS DMA path (CLIO 0x304, MADAM 0x540/0x544, done bit + FIQ).
* Added side-effect free `peek8` for MCP/debugger memory reads.
* Restored ZMD media selection before replacing machine state; sandbox tests
  for symlink escapes.
* CD-ROM MODE SENSE(6).
* Established with the reference emulator that the OS on the Psychic Detective
  disc loads by frame 600 in Opera; RePlay3DO does not reach it yet.

### Round 4 (boot differential and license audit)

* CLIO power-on state (`0x28 = 1`, `0x400 = 0x80`) from reference observation;
  the Boot ROM now issues CD-ROM commands.
* PC-tagged MMIO trace for differential verification.
* License audit (`docs/license-audit.md`), generated third-party license
  bundle and dependency inventory, `deny.toml`, CI license job.
* Known advisory follow-ups: `bincode` unmaintained; `zip` advisories through
  `zmd-core`.

### Round 5 (CD-ROM/XBUS and provenance)

* XBUS register direction corrected (`0x580` status, `0x5C0` data), which
  changes how the Boot ROM and CD-ROM exchange data.
* Additional license audit: per-subsystem provenance comparison, audit target
  record, FreeDO commercial-condition classification, missing license texts,
  ZMD/zip advisory assessment.
* Shared differential-analysis reuse notes.

### Round 6 (3DO CD-ROM packet protocol)

* CD-ROM rewritten around the real 3DO protocol: 7-byte packets at `0x580`,
  responses at `0x580`, data at `0x5C0`, MSF-addressed read command `0x10`.
* XBUS command writes now push one byte per 32-bit store, matching the
  reference byte-wide FIFO.
* Drive identification responses (`0x82`, `0x8B`, `0x8C`, `0x8D`) and a data
  FIFO fed from the disc.
* The Boot ROM issues read packets; sector transfer and OS load are still not
  reached (poll handshake).

### Round 7 (CD-ROM state fixes and MIT eligibility audit)

* CD-ROM: poll state after commands, full transfer-state reset on disc change,
  READ replaces an unconsumed transfer, FIFO reset clears partial packets,
  bounded response FIFO, ISO volume id keeps interior spaces.
* Tests: full-sector and multi-sector reads, poll transitions, disc change,
  READ competition, error path, volume id.
* License: round-7 deep audit with independent license and provenance reviews;
  MIT verdict `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; trapexit credit added.

### Round 8 (full-code similarity measurement and audit)

* Local cross-language token-similarity comparator and measured coverage.
* 4DO mirror inspected (no LICENSE file) and license-analyzer-rs checked
  (no implementation).
* CD-ROM: disc change clears leadout/disc id/error; read failure is
  distinguishable from valid zero data.

### Round 9 (poll control split)

* XBUS poll register separated into control bits and the derived
  response-pending state; the power-on control bit is cleared by writing
  `0x80`.
* Zero command packet returns the observed `0x82` response.
* Instruction-window alignment against the reference localized the first
  divergence to the CD driver state after the read packet.
* Audit document: overstated MIT sentence corrected.

### Known issues

See [KNOWN_ISSUES.md](../KNOWN_ISSUES.md). Highlights: DSP instruction
semantics, CHD, CEL scaling, CD-ROM completeness; BIOS boot and game boot are
`BLOCKED_ENVIRONMENT` (no BIOS available).

### Not included

* No BIOS, font ROM, game data, NVRAM or save states.
* No finalized project license (pending Owner decision).
