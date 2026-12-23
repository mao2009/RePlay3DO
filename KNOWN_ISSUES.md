# Known Issues

Round 4 state (`v0.1.0-alpha.1`). An item is a `MERGE_BLOCKER`
only for license violations, copyrighted data, host damage, security issues, an
unbuildable deliverable or faked results - none are currently open in that
class.

## Emulation accuracy

| ID | Severity | Area | Description | Status |
|---|---|---|---|---|
| KI-001 | High | DSP | ALU operations, shifter subset, flags, operand fetch/writeback and basic control flow are implemented. Conditional branches (`BRCONDTAB`), the exact register-file mapping (`REGCONV`/`RMAP`) and multiplier pipeline exactness are not. Unsupported encodings are counted. | Partial |
| KI-002 | High | CD-ROM | The 3DO packet protocol (7-byte commands at 0x580, responses at 0x580, data at 0x5C0) is implemented with init commands and the MSF read command; sector data is fed from the disc. The poll handshake is implemented (data-ready/status-ready) and the Boot ROM consumes real sectors (137 by frame 1200). The data FIFO is byte-wide for word/halfword reads. The boot code does not yet drive XBUS DMA (KI-025). | Partial |
| KI-003 | High | MADAM | CEL engine supports unscaled and axis-aligned scaled cels, 1/2/4/6/8/16 bpp, PLUT, packed PRE0, full-RAM addressing. Rotation/shear, surface mapping, transparency/overlay modes and CLUT DMA are missing. | Partial |
| KI-004 | Medium | MADAM | VDL display supports 16 bpp direct and 8 bpp CLUT lines; other formats and the full CLUT DMA path are missing. | Partial |
| KI-005 | Medium | CLIO | Timer scan-period semantics are approximate (truncating, see KI-034); SPORT is a simple register model, not the serial protocol. | Partial |
| KI-006 | High | Timing | VCNT/HCNT scanline counters, the VINT compare interrupt and a line-accurate VDL walker are implemented; there is no line-accurate DMA scheduler and the field/PAL model remains partial. | Partial |
| KI-007 | Medium | CPU | No prefetch/data abort generation, no coprocessor support (raises undefined), cycle counts are approximate (one cycle per instruction plus bus waits). | Partial |
| KI-008 | Medium | CPU | Conditional 1111 (NV) is treated as never. ARMv3 has no Thumb/BX; those encodings are not specially diagnosed. | Partial |
| KI-009 | Medium | CHD | CD CHD sector reads are implemented via `chd-rs`, but the embedded track table is not parsed: one data track covers the image and audio-track byte order is unhandled. Not verified with a real CHD in this environment. | Partial |
| KI-010 | Low | ZMD | All media objects are enumerable and selectable, and the selection is restored from save states. Multi-file CUE inside ZMD, archive-level disc identity and non-STORE entries are limited by the CUE assumptions. | Partial |
| KI-011 | Low | Media | Multi-file CUE addressing uses one base convention (file 0 starts at LBA 0, later files at their first track). Unusual pregap layouts may be misaddressed. | Partial |
| KI-012 | Low | Save state | A state made with a different BIOS loads with a warning instead of being rejected. | By design |

## Platforms and front ends

| ID | Severity | Area | Description |
|---|---|---|---|
| KI-013 | Medium | GUI | No audio output, no gamepad backend, no fullscreen toggle. The GUI cannot run in this environment (no display server). |
| KI-014 | Medium | libretro | Runtime loading in RetroArch is verified (core loads and runs under 1.22.2 with Xvfb/llvmpipe, see `scripts/retroarch-run.sh`). `retro_get_memory_data` pointers become invalid after a save-state load; use them only between calls. |
| KI-015 | Medium | Android | `aarch64-linux-android` compiles but cannot link without an Android NDK. No Android runtime verification. |
| KI-016 | Low | Windows/macOS | Build paths exist but no cross toolchain was available; not built or run. |

## Verification gaps

| ID | Severity | Area | Description |
|---|---|---|---|
| KI-017 | High | BIOS | The Opera Boot ROM is available locally (not committed). The in-disc 3DO OS now loads and executes; the CLI rejects the 128 KiB Boot ROM and needs a 512 KiB/1 MiB/2 MiB image. |
| KI-018 | High | Games | No commercial game has been verified to boot. RePlay3DO now loads and starts the in-disc OS from the Psychic Detective disc; game launch is not reached (KI-024, KI-031). |
| KI-019 | Medium | Disc swap | Auto/no/manual reset policies are implemented and tested at the API level; the Psychic Detective 1->2->3->1 gameplay path has not been reproduced. |
| KI-020 | Low | DSP clock | The DAC cadence uses a 25 MHz-derived tick constant while the machine feeds 12.5 MHz ARM cycles (~22 kHz effective). The 3DO DSP clock topology is unconfirmed; recorded as an open question, not guessed. |

## Licensing and tooling

| ID | Severity | Area | Description |
|---|---|---|---|
| KI-021 | Medium | License | No project license has been chosen; this requires an Owner decision (`LICENSE-NOTES.md`). It blocks public redistribution, not development. |
| KI-023 | Low | Save state | A crafted state can still request a large allocation from a length prefix; serde's cautious size hint and the 64 MiB input cap bound it, but it has not been fuzzed. |
| KI-029 | Medium | CD-ROM | The CD-ROM interrupt is delivered from CLIO INT0 bit 2 to the ARM FIQ input and tested end-to-end. The device only raises it on disc change; command completion/read-error interrupts are not generated (semantics unproven). |
| KI-030 | Low | CD-ROM | A read packet with sector count 0 is treated as one sector, and MSF below the 2-second lead-in saturates to LBA 0; both semantics are unconfirmed. FIFO consumption by access width (status vs data) is also unconfirmed and untested. |
| KI-027 | High | Supply chain | `zip` advisories (RUSTSEC-2026-0367/0368/0369/0429/0545/0548) are reachable through `zmd-core`; do not process untrusted ZMD archives until it is updated. |
| KI-028 | Medium | Supply chain | `bincode` 1.3 is unmaintained (RUSTSEC-2025-0141); a successor format should be evaluated. |
| KI-026 | Low | Save state | A ZMD media selection is not restored when the saved tray was open; the selection is reset instead. |
| KI-024 | High | Boot | RePlay3DO loads the in-disc 3DO OS into RAM and transfers control to it (Sherry/Operator/FileSystem present, CPU executing DRAM OS code). It does not yet reach a game: the OS issues `0x83` READ_ID, which is deliberately unsupported (KI-031), and further OS initialization is incomplete. |
| KI-025 | Medium | XBUS | The XBUS DMA path is exercised by synthetic unit tests (transfer, bounds, done bit, FIQ 29) but was not triggered by the boot ROM in the observed runs (`xbus_dmas = 0`). |
| KI-022 | Low | Analyzers | `documentation-analyzer`, `cargo-architecture`, `knowledge-base` and `quality-scope` were built/run. `architecture-analyzer --strict` reports warnings only (unsafe FFI boundary and macro/cfg analysis gaps), no architecture violations. |

| KI-031 | High | CD-ROM | `0x83` READ_ID is unimplemented and deliberately unsupported (no fabricated payload). The OS issues it after startup; the reference's payload is drive-persona data of unproven provenance, so implementing it needs a provenance decision first. |
| KI-032 | Low | Save state | The save-state format version was bumped to 2 in round 10 (MADAM VDL state); older states are rejected with `BadVersion`. |
| KI-033 | Medium | MADAM | CEL VRAM write-back uses `display_base` (last VDL bitmap override) rather than the reference's REGCTL3 + XY2OFF addressing; a VDL without the override word can leave it stale. |
| KI-034 | Medium | CLIO | Timer register write semantics are simplified: 0x200/0x208 are plain overwrites (reference OR-on-write), 0x204/0x20C clear arms are inert, and 0x220 is not masked to 0x3FF. The timer scan period truncates instead of using 16.16 fixed point. |

## Reporting

Include the RePlay3DO version, command line, disc/BIOS checksums, the JSON
summary (`--json`) and log lines.

## Round 16 update (2026-12-23)

| ID | New state |
|---|---|
| KI-023 | A deterministic mutation test now feeds crafted and truncated payloads to the save-state decoder, but there is still no coverage-guided fuzzing in this environment. |
| KI-024 | The OS now passes XBUS probing, drive init and FileSystem startup. The next blocker is Operator folio startup (`couldn't open 'Operamath' folio, err -784527340`, then `no shell task`); LaunchMe is not loaded and no game code runs. See KI-035. |
| KI-025 | XBUS DMA now runs during boot: 86 transfers with the pinned oss-3do-bios build, and a transferred buffer was matched byte-for-byte against the disc image. |
| KI-029 | Controller responses now reach the interrupt line, and the controller reply queue is bounded. Command-completion interrupt semantics are still level-based and unproven. |
| KI-031 | READ_ID is implemented with the observed persona payload; the provenance question (observed, not specified) remains open. |
| KI-035 | High | Operator | Folio startup fails after FileSystem init with err `0xD13D1014` for Operamath/graphics/audio and no shell task. The modules are present in RAM (including at the reference address `$040F00`), so the failure is in folio registration/task startup, not disc loading. Not yet diagnosed. |
| KI-036 | Low | Reference BIOS | The oss-3do-bios worktree is shared with another session and rebuilt concurrently; pin a commit and sha256 for every emulator result. |

## Round 17 update (2026-12-23)

| ID | New state |
|---|---|
| KI-035 | Investigated further: the error `0xD13D1014` is an OS-defined constant of the `0xD13D10xx` family (present in the loaded Operator/FileSystem code), not garbage. The operamath module is byte-correct at `0x040F00` (disc LBA 306-308), its private folio node matches 5DO's, and a shell task object exists; the module entry is never started. Still open. |
| KI-037 | A `cargo-fuzz` target for save-state decoding exists, but only that target has been run; the other targets listed in the round-17 plan (CD packets, XBUS, CUE/BIN, ZMD, MCP, ARM, DSP) are not covered yet. |

## Round 19 update (2026-12-23)

| ID | New state |
|---|---|
| KI-035 | Narrowed, still open. The error value is stored by Operator at `0x321D8` from the literal at `0x32250` when a request's flags word (`+0x58`) has bit 30 set. The `OpenFolio` path is SWI `0x10024` -> kernel `0x1b0a4` -> generic open `0x1ac28` -> `0x20b94` -> message send `0x25990`/`0x25818`; the negative send result becomes the open error. The cached PrivServer port at `0x26bb4` is a valid id (`0x1b`), so the server-name lookup is not the failure. The PRIVFOLIO images are loaded into the shared `0x40000+` region but their entries never execute (no PC in `0x40F00..0x80000` over 3000 frames), and only `IdleTask`, `Operator` and `Catapult` task records exist. |
| KI-035 correction | The round-17 note that `0x040F00` is operamath and matches 5DO should not be relied on: `0x40000+` is a reused load region (frame 600: Operamath, frame 3000: Audio), and 5DO never executes the module code at its `0x40F00` (HLE likely produces the banners, not proven). |
| KI-036 | The pinned BIOS was rebuilt independently in round 19 from `72caebf` in a separate clone; the SHA-256 matched `22a16ce7...`. The shared worktree is still not used for results. |
