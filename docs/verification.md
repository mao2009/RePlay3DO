# Verification Report - v0.1.0-alpha.1

Date: 2026-12-22
Host: Frey, Linux x86_64, Rust 1.100.1 stable

## Quality gates

| Gate | Command | Result |
|---|---|---|
| Build | `cargo build --workspace` | PASS |
| Release build | `cargo build --release --workspace` | PASS |
| Tests | `cargo test --workspace` | PASS (39 tests at the round-1 candidate; 65 at the round-2 HEAD) |
| Format | `cargo fmt --all --check` | PASS |
| Clippy | `cargo clippy --workspace --all-targets` | PASS with non-blocking warnings |
| CLI start | `replay3do --help`, `run`, `inspect`, `verify`, `benchmark` | PASS |
| MCP init | initialize / tools/list / run_frames over stdio | PASS |
| libretro artifact | `libreplay3do_libretro.so`, 25 `retro_*` exports | PASS (build) |
| License check | `cargo metadata` + `cargo deny check licenses bans sources` | PASS for third-party deps; project license pending (`BLOCKED_LICENSE`) |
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

## Independent review

| Field | Value |
|---|---|
| Reviewer | `reviewer` subagent (separate session/context), model SubQ Savant 1.4 Free (`subq-savant-1.4-free`, opencode-go) |
| Review SHA | `2779c9d` |
| Base SHA | `e78b78f` |
| Result | OK with notes; 0 MERGE_BLOCKER |

Findings and Supervisor disposition:

| ID | Severity | Finding | Disposition |
|---|---|---|---|
| R3DO-01 | MAJOR | SBC/RSC passed the inverted carry | FIXED (carry-in corrected, regression test added) |
| R3DO-02 | MAJOR | C/V updated by arithmetic without the S bit | FIXED (flag updates gated, regression test added) |
| R3DO-03 | MAJOR | Sub-word MMIO lane order was little-endian | FIXED (big-endian lane extraction, unit tests added) |
| R3DO-04 | MEDIUM | Save state decode trusted unbounded lengths | FIXED (bincode byte limit + buffer-size validation, test added) |
| R3DO-05 | MAJOR | libretro SET_VARIABLES / SET_CONTROLLER_INFO payloads malformed | FIXED (proper null-terminated structures) |
| R3DO-06 | MINOR | DSP sample cadence may assume the wrong clock domain | FOLLOW_UP (unproven; recorded as KI-019) |
| R3DO-07 | MINOR | CUE offset subtraction could underflow | FIXED (checked subtraction, test added); a related track-to-file association bug found while verifying was also fixed |
| R3DO-08 | MINOR | Mode 2 Form 2 payload silently treated as Form 1 | FIXED (2324-byte payload, test added) |

No reviewer finding was accepted blindly: each was checked against the code
before fixing. The reviewer could not run builds or git in its session, so its
build-related claims remain covered by this report's own gate results.

### Post re-review follow-ups

The second independent review (`fb63e3a`) verified all seven fixes and reported
five new P2 notes. Four were fixed directly afterwards with tests:

* N1: libretro core options are now read back with `GET_VARIABLE` and applied
  to the swap policy and DSP audio setting.
* N2: Mode 2 / 2336 Form 2 sectors now return the 2324-byte payload.
* N3: save-state files are size-checked before being read into memory.
* N4: the CUE offset and length loops now use one base convention.
* N5: MSF parsing uses checked arithmetic and rejects overflowing values.

These were addressed after the final review and covered by the test suite; no
third review was run (over-review prevention). MERGE_BLOCKER count remains 0.

## Round 2 verification

Date: 2026-12-22
Base HEAD: `54348e6`

| Gate | Command | Result |
|---|---|---|
| Build | `cargo build --workspace` | PASS |
| Release build | `cargo build --release --workspace` | PASS |
| Tests | `cargo test --workspace` | PASS (66 tests) |
| Format | `cargo fmt --all --check` | PASS |
| Clippy | `cargo clippy --workspace --all-targets` | PASS with non-blocking warnings |
| CLI | `replay3do run/inspect/verify/benchmark` | PASS |
| MCP | initialize / tools/list / tools/call over stdio | PASS |
| libretro | `.so` builds, `retro_*` exports present | PASS (build only) |
| Media | ISO, CUE/BIN, M3U, disc swap, ZMD error path | PASS |
| Copyrighted data | no BIOS/ROM/game/NVRAM/state committed | PASS |
| Android arm64 | cross build | FAIL at link (no NDK) - `BLOCKED_ENVIRONMENT` |

### ARM60 differential verification

No reference ARM emulator (qemu-arm, Unicorn, Capstone) is installed, so
cross-implementation differential testing could not be run. Verification is by
spec-derived instruction tests: condition codes, barrel shifter (immediate,
register and large shifts), ADC/SBC carry chains, RSB/RSC, test opcodes,
single and block transfers in all addressing modes, unaligned LDR rotation,
SWP/SWPB, PC read/write, MRS/MSR banking, FIQ r8-r12 banking, SWI/undefined
exceptions, IRQ entry and return, MLA and signed long multiply. A real MLA bug
(wrong accumulate register) was found and fixed this way.

### CR disposition

| CR | Area | Result |
|---|---|---|
| CR-01 | DSP semantics | PARTIAL (ALU subset implemented; branches/register map open) |
| CR-02 | CD-ROM/XBUS | PARTIAL at round 2 (CDB model); superseded in round 6 by the 3DO packet protocol |
| CR-03 | INQUIRY panic | FIXED + regression test |
| CR-04 | MADAM/CEL | IMPROVED (scaling, full-RAM addressing; rotation open) |
| CR-05 | CLIO/IRQ/timer | FIXED reset path, VDL IRQ; timing approximate |
| CR-06 | CPU/device sync | PARTIAL (per-field IRQ; no line scheduler) |
| CR-07 | MMIO/memory map | FIXED sub-word lanes and RMW side effects |
| CR-08 | Save state | FIXED (CD-ROM/reset/input/ZMD saved, bounded, validated, atomic media) |
| CR-09 | libretro disk control | FIXED |
| CR-10 | libretro ABI/execution | IMPROVED (callbacks outside lock, errors logged, honest BIOS/extension reporting) |
| CR-11 | CHD | IMPLEMENTED (real sector reads; TOC parsing open) |
| CR-12 | ZMD | IMPROVED (multi-media selection, save-state coherence) |

### Analyzer results (round 2)

Tools were cloned from the Owner's GitHub repositories and built into
`/tmp/analyzers` with `cargo install` (no system changes, no sudo).

| Analyzer | Version | Interface | Result |
|---|---|---|---|
| architecture-analyzer (`cargo-architecture`) | local HEAD 0.1.0 workspace | CLI | 0 architecture violations; `--strict` reports 34 unsafe-FFI warnings (libretro boundary) and 70 macro/cfg analysis-gap warnings |
| documentation-analyzer | 0.1.0 | CLI | `OK: no diagnostics` |
| knowledge-base | local HEAD | CLI | 3 entries validate (`pass: 3 entries, 0 qa cases`) |
| quality-scope | local HEAD | CLI | see the final report |
| ui-ux-analyzer | - | not run | GUI work is out of scope for this round |

Detected and fixed: the architecture contract initially mixed layers (GUI and
libretro depended directly on device crates) - the shared types are now
re-exported by the core and the frontend dependencies were removed. The
documentation contract needed an `engineering-notes` type for `docs/*.md`.

### Independent review of the round-2 candidate

| Field | Value |
|---|---|
| Reviewer | `reviewer` subagent (separate session/context), model SubQ Savant 1.4 Free (`subq-savant-1.4-free`, opencode-go) |
| Review SHA | `82f0307` |
| Base SHA | `54348e6` |
| Result | BLOCK: 1 MERGE_BLOCKER (R2-01), then OK after fixes |

| ID | Severity | Finding | Disposition |
|---|---|---|---|
| R2-01 | MAJOR | MCP sandbox could be bypassed through paths embedded in CUE/M3U/save-state content | FIXED: media paths are confined to the allowed root (`confine_path`), including save-state media lists; regression test added |
| R2-02 | MEDIUM | ZMD cue parser could overflow MSF arithmetic | FIXED: shared checked `msf_to_lba` |
| R2-03 | MEDIUM | READ TOC MSF conversion could overflow | FIXED: saturating add + BCD clamp |
| R2-04 | MEDIUM | ZMD `read_sector` used the last track's sector form | FIXED: uses the form of the track containing the LBA |
| R2-05 | MEDIUM | Crafted CEL scale factors could hang the blitter | FIXED: destination clipped to the visible area |
| R2-06 | MINOR | Stale test count in the round-1 table | FIXED |

The reviewer had no shell in its session, so it could not run tests or read the
committed diff; its findings were checked against the code by the Supervisor
before fixing. Residual risk recorded: a crafted save-state length prefix may
still cause a large allocation; serde's cautious size hint and the 64 MiB input
limit bound it, but no fuzz test was run.

## Round 3 verification (boot attempt)

Date: 2026-12-22
Base HEAD: `ce2f142`

### Reference material (not committed)

Opera Boot ROM: `/tmp/opera-boot.bin`, 131072 bytes, md5
`ad43f7905ba53da48c0b8d9643fb8cec`, sha256
`6cbd0664c36e64c315b699b43dfc27c176597ef8f393279f199986fa5b6ba3bb`
(matches `opera_boot.h`), GPL-2.0-only, project `trapexit/opera-boot`. It was
used only as a local test ROM; it is not in the repository or the artifacts.

Reference emulator: the existing `opera-test-harness` and
`opera_libretro.so` in the rorqual worktree. A **copy** of that worktree in
`/tmp/opera-ref` was instrumented with a PC trace for observation; the
original worktree was not modified.

### Boot stages reached by RePlay3DO

| Stage | State |
|---|---|
| Boot ROM load | PASS (user-supplied ROM) |
| CPU instruction execution | PASS |
| Hardware initialization | PARTIAL (stack from MSYSBITS, CLIO, VDL counters, XBUS helper) |
| CD-ROM access | Commands issued: 0 |
| Disc recognition | Not reached |
| OS load | Not reached |
| OS control transfer | Not reached |
| Game start | Not reached |

### First divergence

At trace index 29642 (before the cycle fix) the VCNT delay loop branched
differently; after the MSYSBITS and cycle-model fixes the boot runs much
further. The remaining gap is measured by PC-set comparison: after 600 frames
RePlay3DO visits 201 distinct PCs, all in the Boot ROM, while Opera visits
1245 including the DRAM CD/XBUS routines. Opera's frame-600 save state
contains the loaded 3DO OS (`CD001`, `Sherry`, `Operator` strings), proving the
reference loads the disc OS. RePlay3DO does not yet.

### Corrections made this round

* MADAM `MSYSBITS` reports the memory configuration (`(DRAM MiB << 4) | VRAM MiB`).
* ROM instruction fetch costs 17 cycles (matching Opera's 35/2 model).
* Live `VCNT`/`HCNT` scanline counters and the `VINT` compare interrupt.
* XBUS DMA path (CLIO 0x304 -> MADAM 0x540/0x544 -> memory, completion bit in
  CLIO 0x400, FIQ 29).
* CR-R2-02: side-effect free `peek8` for debugger/MCP memory reads.
* CR-R2-03: ZMD media selection restored before any machine state is replaced.
* CR-R2-04: sandbox tests for symlink escapes and dangling symlinks.
* CD-ROM `MODE SENSE(6)` added. `0x83` is not a standard CDB and remains
  unidentified; it is handled as unsupported with an illegal-request sense
  rather than guessed.

### Quality gates (round 3)

Build, release build, 77 tests, fmt, clippy (warnings only), CLI/MCP smoke tests,
libretro build, Analyzer runs and copyright/license checks - see the final report.

### Independent review of the round-3 candidate

| Field | Value |
|---|---|
| Reviewer | `reviewer` subagent (separate session/context), model SubQ Savant 1.4 Free (`subq-savant-1.4-free`, opencode-go) |
| Review SHA | `3a8f2d0` (base `ce2f142`) |
| Result | OK with notes, 0 MERGE_BLOCKER, 7 P2 notes |

| ID | Note | Disposition |
|---|---|---|
| F1 | Live VCNT/HCNT invisible to byte/halfword reads | FIXED (sub-word reads use the live counters) |
| F2 | VINT1 stored but never compared | FIXED (both VINT registers raise the interrupt) |
| F3 | ROM byte/halfword decode missing after overlay; `rom_word` could panic at a bank end | FIXED (ROM window decoded for all widths; bounds-safe) |
| F4 | No tests for the new boot-critical paths | FIXED (fetch cost, ROM sub-word, DMA bound, VINT0/1, MSYSBITS reset) |
| F5 | Huge guest DMA length could stall the emulator | FIXED (loop bounded by the writable region) |
| F6 | MSYSBITS hardcoded, not tied to bus sizes | FIXED (DeviceBus sets it from DRAM/VRAM sizes; reset test) |
| F7 | ZMD selection is not restored when the saved tray is open | FOLLOW_UP (recorded as KI-026) |

The reviewer had no shell, so it could not run the tests or read the committed
diff; its claims were checked against the code by the Supervisor. The fixes were
covered by the test suite and not re-reviewed (over-review prevention).

## Round 4 (boot differential and license audit)

* Reference MMIO traces: an isolated Opera copy logged every `mreadw`/`mwritew`
  with PC; RePlay3DO logs the same through `--trace-mmio`. Filtered to the
  device/ROM window and collapsed over repeated polls, the first 3,966 entries
  are identical.
* First divergence: after the XBUS helper, RePlay3DO takes a VCNT delay at
  `0x1a24` while Opera reads CLIO `0x84` at `0x254`. The CD-ROM poll value
  `0x410` also differs (`0x8000` vs `0`), which is a CLIO FIFO status register
  that RePlay3DO does not model.
* CLIO power-on state fixed from the reference: `0x28 = 1`, `0x400 = 0x80`.
  With it the Boot ROM issues CD-ROM commands (5) for the first time.
* License audit: see `docs/license-audit.md`.

### Round 4 independent reviews

| Field | Code review | License audit review |
|---|---|---|
| Reviewer | `reviewer` subagent, SubQ Savant 1.4 Free | `reviewer` subagent, SubQ Savant 1.4 Free |
| Review SHA | `3887490` | `3887490` |
| Base SHA | `27e0b39` | - |
| Verdict | OK with notes, MERGE_BLOCKER 0 | `PROVENANCE_REVIEW_REQUIRED`, MERGE_BLOCKER 0 |

Code notes R4-01..R4-07: added CLIO power-on reset test, MMIO trace test,
PC tagging in single-step, side-effect free CD data peek; documented the
word-only MMIO trace; refreshed stale docs.
License notes LR-01..LR-06: inventory re-pinned, license-text bundle
generated, MIT verdict qualified, per-package inventory added, MPL removed
from the allow list, `cargo deny` added to CI.

## Round 5 (CD-ROM/XBUS correction and provenance audit)

* XBUS register layout corrected to the reference decode: reads at `0x580`
  return FIFO status, reads at `0x5C0` return data; writes keep command at
  `0x580` and parameters at `0x5C0`.
* Boot measurement: 38 CD-ROM commands by frame 1800, 0 sectors, no DMA, no
  OS load. First XBUS register divergence is the poll value at PC `0x484`.
* Additional provenance audit: per-subsystem comparison, audit target record,
  FreeDO commercial-condition classification, five packages without license
  files, ZMD/zip advisory assessment (`docs/license-audit.md` §11-12).
* Shared-analysis reuse notes: `docs/analysis-framework.md`.

## Round 6 (3DO CD-ROM packet protocol)

* The 3DO drive protocol was identified from reference observation: 7-byte
  command packets at `0x580`, responses at `0x580`, data at `0x5C0`.
* The read packet `0x10` carries an MSF address with the CD lead-in. This was
  proven by matching every reconstructed 2048-byte sector against the disc
  image: `[10,00,02,00,...]` -> LBA 0, `[10,00,02,46,...]` -> LBA 70,
  `[10,00,05,02,...]` -> LBA 227.
* RePlay3DO now implements packet assembly, the init command responses
  (`0x82`, `0x8B`, `0x8C`, `0x8D`), the `0x10` read command, the response
  FIFO and the data FIFO. The Boot ROM issues read packets.
* Not reached: the Boot ROM's poll loop after a read packet does not terminate,
  so no sector data is consumed and the OS is not loaded.
* Unit tests cover MSF conversion, read packets returning the addressed
  sector, drive identification, unknown-command accounting and poll state.

## Round 9 (poll control split)

* CLIO/XBUS poll register split into control bits (power-on `0x80`, cleared by
  writing `0x80`) and the derived response-pending bit. The reference reports
  `0` while a sector read transfer is active.
* The zero command packet returns the observed `0x82` response.
* Disc change clears the guest-visible error, leadout and disc id state.
* Instruction-window comparison after the fifth command packet: the first
  35,143 PCs are identical to the reference, then the reference branches at
  PC `0x530` based on a driver state variable. The driver state is fed by the
  drive responses, so the remaining gap is in the response stream.
* Not reached: sector consumption, OS load, game boot.

## Round 10 (in-disc OS load and byte-wide XBUS FIFO)

Date: 2026-12-22. Base HEAD: `9a450e9`.

* **First divergence (round-9 question) resolved.** The instruction at PC
  `0x530` is `BLNE 0x4C4` (condition NE, Z flag only - not a signed `BLT`).
  Both CPUs execute it correctly; the operands differed because the CD-ROM
  poll register returned 0 during a READ transfer. The reference reports
  `POLDT` (data ready) during the transfer. `0x83` READ_ID is not sent before
  this divergence - the 0x83 hypothesis is refuted for it.
* **XBUS CD-ROM FIFO width.** The guest drain loop is `LDR r12,[CLIO,#0x5C0]`
  then `STRB r12,[r0],#1`. A 32-bit read must therefore pop one byte, not four.
  Word and halfword reads of the data window now pop exactly one byte. Before
  the fix the driver got 512 real bytes plus zeros per sector and retained
  nothing.
* **Boot result.** The in-disc OS (`Sherry`, `Operator`, `FileSystem`) is
  loaded into RAM and the CPU executes it in DRAM by frame 1200. 137 sectors
  consumed, 0 XBUS DMA, 0 unsupported commands at that point. The OS later
  issues `0x83` (unsupported) and initialization does not reach a game.
* **CLIO timer/VDL interrupt fix.** The timer register stride/control layout
  and the VINT0/VINT1 INT0 bit mapping were corrected; the early-OS FIQ loop
  at `0x188AC` no longer repeats forever.
* **RetroArch runtime.** The libretro core loads and runs 600 frames under
  RetroArch 1.22.2 with Xvfb/llvmpipe (`scripts/retroarch-run.sh`).
* **Similarity comparator v2.** Local windows, number mode, cross-language
  canonicalization, reproducibility JSON and a self-authored fixture suite
  (8 cases: 6 expected detections, 0 false positives). Repository scan: 0
  whole-file containment flags; highest local coverage 0.649 in
  `cpu/src/lib.rs`, manually confirmed as a normalization false positive.
* **Quality gates.** `cargo build` and `--release` PASS; `cargo test
  --workspace` 148 passed at the final round-10 tree; fmt PASS; clippy warnings only;
  `cargo deny` bans/sources OK, licenses/advisories fail only on the known
  unlicensed own crates and zip/bincode advisories.
