# Phase 2 Round 19 Worker B — Alpha HW inventory + one spec-clear implementation

Worktree: `/tmp/r19s19/b-hw`, branch `phase2/r19-b-hw`, base
`533065e3e000a186689aa15527d7b04168ea7588`. Scope: Alpha hardware inventory
(CEL/graphics, VDL/display, DSP BGM/SFX, controller, NVRAM save/load,
DMA/IRQ/timer) plus one spec-clear product fix and its regression test.
No other worktree, PR19, or Worker A file was touched (Worker A's likely
surface — SWI/folio/scheduler in `machine.rs`, CPU SWI, `debugger.rs`,
`replay3do-trace` — was deliberately avoided).

Spec basis (in-repo only): `ARCHITECTURE.md`, `COMPATIBILITY.md`,
`KNOWN_ISSUES.md`, `docs/savestate-v6.md`, `docs/license-audit.md`
(§16.1, §16.10, §16.11, §16.12), `docs/progress.md`,
`docs/integration-round26.md`, `docs/verification.md`,
`docs/phase2-r4-operator-analysis.md`, `docs/phase2-r5-operator-analysis.md`,
`knowledge/HW-3DO-001.md` and `knowledge/HW-DSP-001.md`. No external emulator
source was read or copied for this implementation; there is no license
contamination in the diff.

Status key: **IMPLEMENTED** (documented behaviour present and tested),
**PARTIALLY** (documented core present with named, counted or documented
gaps), **MISSING** (no implementation), **INCORRECT** (implementation
contradicts an in-repo spec), **UNVERIFIED** (behaviour exists but its
hardware correctness is explicitly unproven in-repo),
**NOT_REQUIRED_FOR_ALPHA** (out of Alpha scope or deliberately by-design).

## 1. Alpha HW inventory

### CEL/graphics

| Sub-item | Status | Implementation evidence | Test evidence | Spec comparison |
|---|---|---|---|---|
| CCoB list walk, skip/last, full-RAM addressing, clipping, PLUT/PDATA | IMPLEMENTED | `crates/replay3do-madam/src/lib.rs:1010` (`run_cel_list`), `:1127` (`cel_pipeline`), `:233`, `:1275`, `:1361` | `madam/src/lib.rs:2292`, `:2306`, `:2338`, `:2419`, `:2559`, `:2852`, `:2873` | `ARCHITECTURE.md` MADAM; `KI-003` subset |
| 1/2/4/6/8/16 bpp literal, packed PRE0, PRE1 WOFFSET/LRFORM, PMODE overlay, PPMP/AV blending | IMPLEMENTED | `madam/src/lib.rs:1463` (`blit_cel`), `:1852` (`draw_packed_cel`), `:1726`, `:1769`, `:1563`, `:1433` | `madam/src/lib.rs:2209`, `:2315`, `:2364`, `:2395`, `:2446`, `:2579`, `:2598`, `:2617`, `:2635`, `:2654`, `:2692`, `:2704`, `:2717`, `:2729`, `:2791`, `:2946`, `:2990`, `:3009`, `:3042`, `:3067`, `:3094`, `:3115`, `:3150`, `:3313`, `:3552` | Exceeds `KI-003` text (rotation/shear/overlay now present); `docs/license-audit.md` §16.3 |
| Axis-aligned scaling, affine rotation/shear, perspective HDDX/HDDY, winding cull, work budget | IMPLEMENTED | `madam/src/lib.rs:1726`, `:1769`, `:1563`, `:1637`, `:1654` | `madam/src/lib.rs:2209`, `:2757`, `:3182`, `:3222`, `:3259` | `docs/license-audit.md` §16.3; `KI-003` stale on rotation/shear |
| Scaled/rotated packed CELs, singular or oversized CELs | PARTIALLY | `madam/src/lib.rs:1864-1874`, `:1507-1513`, `:1534-1537` count `cel_unsupported` instead of fabricating pixels | `madam/src/lib.rs:3213` (`cel_unsupported == 0` for supported workload) | `ARCHITECTURE.md` "counted as unsupported"; `KI-003` |
| Register-driven CLUT/PLUT DMA (`REG_PLUTDATA`) and transparency modes not covered by PPMP/PMODE | PARTIALLY | `madam/src/lib.rs:625` (`REG_PLUTDATA => {}`); CLUT words are loaded via VDL control words (`:929-949`) | `madam/src/lib.rs:3496`, `:3510`, `:3515` | `KI-003` "CLUT DMA are missing"; no in-repo register-level spec for `REG_PLUTDATA` |
| CEL VRAM write-back addressing (`REGCTL3` + `XY2OFF` vs `display_base`) | UNVERIFIED | `madam/src/lib.rs:795`, `:2505` | `madam/src/lib.rs:2505`, `:2253`, `:2276` | `KI-033` records reference difference; hardware-correct choice not proven in-repo |

### VDL/display

| Sub-item | Status | Implementation evidence | Test evidence | Spec comparison |
|---|---|---|---|---|
| 2048-word register window, ID/MSYSBITS read-only, framebuffer 1024x480 ARGB8888 | IMPLEMENTED | `madam/src/lib.rs:39-47`, `:610-628`, `:1999`, `:2009` | `madam/src/lib.rs:1999`, `:2009`, `:2025` | `ARCHITECTURE.md` MADAM; `HW-BOOT-001` MSYSBITS |
| VDL walker: persist, relative/absolute next, CLUT/DCW/background words, modulo line widths, 16 bpp interleaved direct/CLUT render | IMPLEMENTED | `madam/src/lib.rs:853` (`render_frame`), `:898` (`load_vdl_entry`), `:977` (`render_line`), `:369` (`PIXELS_PER_LINE_MODULO`), `:834` (`bitmap_dma_enabled`) | `madam/src/lib.rs:2044`, `:2077`, `:2100`, `:2119`, `:2135`, `:2158`, `:2180`, `:3342`, `:3362`, `:3372`, `:3421`, `:3444`, `:3462`, `:3475` | `ARCHITECTURE.md` "VDL walking with 16 bpp direct and 8 bpp CLUT line rendering"; `KI-004` (other formats / full CLUT DMA missing) |
| VINT compare interrupt (`VINT0`/`VINT1`), HCNT/VCNT scanline counters, field bit | IMPLEMENTED | `clio/src/lib.rs:41-44`, `:287-294`, `:499-526`, `:632-637` | `clio/src/lib.rs:1071`, `:1081`, `:1172`; `madam/src/lib.rs:2180` | `ARCHITECTURE.md` "VCNT/HCNT scanline counters, the VINT compare interrupt"; `docs/verification.md` F2 |
| Line-accurate DMA scheduler, PAL field model, VCNT phase | PARTIALLY / UNVERIFIED | `clio/src/lib.rs:499-526` (`cycles_per_line = 795`, `lines_per_field = 262`), `madam/src/lib.rs:86-90` (`NTSC_FIELD_LINES = 263`) | `docs/integration-round26.md` §5.3 (61,271 matching instructions then VCNT wrap divergence); `docs/rom-verification-manifest.md:61` | `KI-006`; `docs/integration-round26.md` §6 backlog "VCNT timing model at the wrap boundary"; hardware-correct phase explicitly unverified |

### DSP BGM/SFX

| Sub-item | Status | Implementation evidence | Test evidence | Spec comparison |
|---|---|---|---|---|
| IMEM/DMEM (1024/2048 words), CLIO DSP window decode, semaphore handshake, DAC L/R registers, 44.1 kHz stereo FIFO, AudioFIQ | IMPLEMENTED | `dsp/src/lib.rs:58-105`, `:276-382`, `:404` (`tick`), `:382` (`push_sample`); `clio/src/lib.rs:1091`, `:877`, `:92-95` | `dsp/src/lib.rs:967`, `:1004`, `:1044`, `:1063`, `:1081`, `:1927`, `:1973`, `:1981`, `:1992`, `:2004`; `clio/src/lib.rs:877`, `:897` | `ARCHITECTURE.md` DSP; `docs/savestate-v6.md` AudioFIQ; `KI-020` text is stale (code uses exact `125000/441` on 12.5 MHz) |
| ALU (all 16 codes), 32-position barrel shifter, flags, operand fetch/writeback, jump/jsr/RTS/move/NOP/sleep | IMPLEMENTED | `dsp/src/lib.rs:463`, `:476`, `:516`, `:577`, `:627`, `:435` (`operand`) | `dsp/src/lib.rs:1099`, `:1107`, `:1117`, `:1137`, `:1146`, `:1333`, `:1353`, `:1375`, `:1652`, `:1703`, `:1728`, `:1746`, `:1791`, `:1808`, `:1829`, `:1841`, `:1876`, `:1904` | `ARCHITECTURE.md` DSP; `KI-001` implemented subset |
| Conditional branches (`BRCONDTAB`), register-file mapping (`REGCONV`/`RMAP`), multiplier pipeline exactness, audio FIFO handshaking | PARTIALLY | `dsp/src/lib.rs:494-497` and `:455-458` count `stats.unsupported`; `rbase`/`rmap`/`op_mask`/`rbsr` saved but unused in operand decode (`:161-164`, `:483-486`) | `dsp/src/lib.rs:1107`, `:1808`, `:1825` | `KI-001`; `knowledge/HW-DSP-001.md` lists exact BRCONDTAB encoding as an open question — not spec-clear |
| DSP clock domain | UNVERIFIED | `dsp/src/lib.rs:77-82` (`TICK_CLOCK_HZ = 12_500_000`, exact 44.1 kHz cadence) | `dsp/src/lib.rs:1081`, `:1992` | `HW-DSP-001`, `KI-020` (clock topology unconfirmed; documented as hypothesis, not guessed) |

### Controller

| Sub-item | Status | Implementation evidence | Test evidence | Spec comparison |
|---|---|---|---|---|
| SPORT window port selection, selected-port button mask, disconnected-port zero, reset clears both ports | IMPLEMENTED | `core/src/input.rs:165-179`, `:20-33`; `core/src/bus.rs:504-505`, `:764-765`, `:818`, `:861`, `:907`, `:945`, `:207` | `input.rs:195-380` (11 tests); `bus.rs:2061` (`dma8_bus_reset_rebuilds_idle_pbus_packet_and_empty_fifo_fills_idle`) | `COMPATIBILITY.md` Controllers ("simple register model"); `KI-005` |
| Player-bus joypad packet encoding, end-of-chain `0xFF` word padding, DMA8 delivery, FIFO drain/refill | IMPLEMENTED | `core/src/input.rs:72-156` (`joypad_packet`, `refresh_pbus`, `pop_pbus_byte`); `core/src/bus.rs:566-609` | `input.rs:269`, `:311`, `:333`, `:368`; `bus.rs:2003`, `:2037`, `:2061`, `:2102`, `:2133`, `:2183`, `:2206`, `:2233` | `docs/phase2-r5-ledger.md` CR-R4-02; `docs/savestate-v6.md` v9 addendum |
| Exact SPORT serial shift-register timing, non-joypad pbus devices, legacy `PAD_START`/`PAD_P`→P/X wire mapping and `PAD_X`/`PAD_Y`/`PAD_Z` | PARTIALLY | `input.rs:64-89` documents the unconfirmed translation and ignores X/Y/Z; `COMPATIBILITY.md` "Exact shift-register timing is a known issue" | `input.rs:311`, `:333` pin current translation (including ignored X/Y/Z) | `KI-005`, `docs/phase2-r5-ledger.md:54` — explicitly unconfirmed, no in-repo hardware spec to change it from |

### NVRAM save/load

| Sub-item | Status | Implementation evidence | Test evidence | Spec comparison |
|---|---|---|---|---|
| 32 KiB battery-backed image, load (missing/short/oversized bounded), save, `save_if_dirty`, dirty tracking, CRC32 checksum reporting, survives reset | IMPLEMENTED | `core/src/nvram.rs:9-101`; `core/src/machine.rs:157`, `:845-887`; `core/src/bus.rs:207` (reset leaves `nvram` intact) | `nvram.rs:117-234` (8 tests); `machine.rs:1235`; `docs/trace-api.md:112` | `ARCHITECTURE.md` memory map, `HW-3DO-001`, `COMPATIBILITY.md` Disc swap policy (NVRAM progress across resets) |
| Word-addressed NVRAM window (`0x03140000..0x03180000`) for byte and word reads/writes | IMPLEMENTED | `core/src/bus.rs:68`, `:343-347` (`nvram_index`), `:242-243`, `:488-500`, `:755-761`, `:809-812`, `:855-859`, `:898-901` | `bus.rs:1090` (`nvram_halfword_writes_reach_the_same_cells_as_other_widths`, this round) | `ARCHITECTURE.md` "NVRAM window (`+0x40000`)" |
| **Halfword writes to NVRAM window** | **INCORRECT (fixed this round)** | Was absent from `write16_inner` (`bus.rs:934-944`); added at `:944-948` | New `bus::tests::nvram_halfword_writes_reach_the_same_cells_as_other_widths` (`bus.rs:1090`) | `ARCHITECTURE.md` BE-32 sub-word accesses; `docs/verification.md` CR-07 "FIXED sub-word lanes"; `HW-3DO-001` "Any CPU access" |
| Atomic NVRAM file replacement, exact byte-lane hardware mapping of the 32 KiB window | UNVERIFIED | `nvram.rs:62-73` uses `std::fs::write`; all access widths use the low data byte of the addressed word consistently | `nvram.rs:209` | No in-repo spec requires atomic NVRAM file replacement or defines the byte-lane wiring |

### DMA/IRQ/timer

| Sub-item | Status | Implementation evidence | Test evidence | Spec comparison |
|---|---|---|---|---|
| CLIO 64 KiB register window, INT0/INT1 pending/mask/clear mirrors, bit31 secondary summary, FIQ line, no separate IRQ output | IMPLEMENTED | `clio/src/lib.rs:25-158`, `:287-346`, `:616-660`; `core/src/machine.rs:678-686` | `clio/src/lib.rs:666`, `:677`, `:840`, `:856`, `:865`, `:1148`, `:1163`; `bus.rs:1595` (`dma8_int1_fiq_integration_mask_pending_and_coexistence`) | `docs/phase2-r5-operator-analysis.md:23`, `docs/progress.md:196` ("IRQ 0 ... not a defect"), `docs/license-audit.md` §16.11.4 |
| 16 down-counters, reload/cascade, OR-on-write controls, 10-bit masked delay, 16.16 fixed-point scan period, odd-timer INT0 bit map | IMPLEMENTED | `clio/src/lib.rs:499-615`, `:346-432`, `:51-72` | `clio/src/lib.rs:708`, `:719`, `:730`, `:749`, `:766`, `:788`, `:796`, `:817`, `:966`, `:1172` | `KI-034` is stale: all four listed defects are fixed with named tests (`timer_control_writes_or_and_clear_registers_clear`, `timer_delay_is_masked_to_ten_bits`, `timer_scan_period_keeps_the_half_cycle`) |
| CSTAT reset/DIPIR/watchdog fields, WDOG restart, `0x308` read mirror, `0x400` write guard, DSP IMEM/DMEM window aliases | IMPLEMENTED | `clio/src/lib.rs:100-136`, `:346-498`, `:287-333` | `clio/src/lib.rs:925`, `:937`, `:954`, `:966`, `:1060`, `:1091`, `:1098`, `:1116`, `:1136`, `:1148` | `docs/license-audit.md` §16.1, §16.11.4; `docs/verification.md:289` |
| MADAM DMA8 (control-port pbus): sludge + pbus bytes + 0xFF idle, clamped writes, dest/progress advance, PLAYXEN clear, INT1 bit 0 | IMPLEMENTED | `core/src/bus.rs:566-609`; `madam/src/lib.rs:103-110` | `bus.rs:1346`, `:1382`, `:1403`, `:1425`, `:1460`, `:1494`, `:1558`, `:1595`, `:2003`, `:2037`, `:2061`, `:2102`, `:2133`, `:2183`, `:2206`, `:2233` | `docs/phase2-r3-ledger.md` `06ed749`, `docs/phase2-r5-ledger.md` CR-R4-01..03, `docs/savestate-v6.md` |
| XBUS DMA: CLIO `0x304` edge trigger (byte/halfword/word), CD FIFO → RAM, pacing boundary, underrun accounting, `0x400` DONE, INT0 bit 29 | IMPLEMENTED | `core/src/bus.rs:633-731`; `cdrom.rs:92`, `:718-737`, `:1010-1025` | `bus.rs:1249`, `:1269`, `:1299`, `:1756`, `:1802`, `:1844`, `:1870`, `:1891`, `:1912`, `:1935`, `:1957`; `cdrom.rs:2001-2086` | `docs/phase2-r5-ledger.md` CR-R4-09, `docs/integration-round26.md` §1 (CD pacing), `KI-025` (boot now runs XBUS DMA) |
| CD-ROM command-completion / read-error interrupts, line-accurate DMA scheduler, timer-scan phase | PARTIALLY / UNVERIFIED | `cdrom.rs` raises interrupt on disc change only; `clio/src/lib.rs:538-548` scan phase | `cdrom.rs` interrupt tests; `clio/src/lib.rs:796` | `KI-029` ("semantics unproven"), `KI-006`, `docs/phase2-r5-ledger.md` CR-R4-11 |

### Summary counts (sub-item rows above)

- IMPLEMENTED: 17
- PARTIALLY: 6 (4 `PARTIALLY`, 2 `PARTIALLY / UNVERIFIED`)
- UNVERIFIED: 3
- INCORRECT: 1 (the NVRAM halfword-write gap fixed in this round)
- MISSING: 0 spec-clear Alpha items
- NOT_REQUIRED_FOR_ALPHA: CLIO separate IRQ line (by design, `docs/progress.md:196`, recorded in text, not a table row)

Several `KNOWN_ISSUES.md` entries are stale relative to the code at this base:
`KI-020` (DSP clock cadence now exact 44.1 kHz at 12.5 MHz), `KI-034`
(CLIO timer write semantics implemented with tests), `KI-003` (CEL
rotation/shear/overlay now implemented), and `KI-025` (XBUS DMA now observed
during boot). They are recorded as documentation drift, not product defects.

## 2. Chosen implementation and rationale

**Chosen item: halfword (16-bit) writes to the NVRAM window were silently
dropped (`INCORRECT`).**

Rationale:
1. **Spec-clear from in-repo documents.** `HW-3DO-001` defines
   `0x03100000..0x031FFFFF` as the NVRAM window and diagnostic port and states
   that any CPU access is mapped; `ARCHITECTURE.md` states the NVRAM window is
   `+0x40000` and that the ARM60 is BE-32 with all multi-byte accesses
   big-endian; `docs/verification.md` CR-07 records sub-word lanes and RMW
   side effects as fixed.
2. **Concrete code contradiction.** `DeviceBus::write8_inner`
   (`bus.rs:855-859`), `write_word_inner` (`bus.rs:755-761`), `read8_inner`
   (`bus.rs:809-812`), `read16_inner` (`bus.rs:898-901`) and `read_word_inner`
   (`bus.rs:488-500`) all route `Self::nvram_index(addr)` to `Nvram`. Only
   `write16_inner` (`bus.rs:934-944`) omitted that branch, so a 16-bit store
   fell through to `match addr >> 20`, had no `0x031` arm, and did nothing —
   not even incrementing `stats.nvram_accesses` or setting `nvram.dirty`.
3. **Alpha-relevant and front-end visible.** Battery-backed NVRAM is the
   save/load path referenced by `COMPATIBILITY.md` (disc-swap progress),
   `machine.rs::save_nvram_if_dirty`, and `docs/trace-api.md` (CRC32 trace).
   A guest doing 16-bit NVRAM stores would lose progress without any error.
4. **Testable without BIOS**, in the owning crate (`replay3do-core`), with no
   dependency on Worker A's files.

Higher-impact gaps (DSP conditional branches / register-file mapping, SPORT
serial timing, VCNT phase) were deliberately **not** implemented because
`HW-DSP-001`, `COMPATIBILITY.md`, `KI-001`/`KI-005`, and
`docs/integration-round26.md` §6 explicitly mark their encodings or hardware
correctness as unconfirmed; inventing a mapping would violate the honest
partial-emulation contract.

## 3. Implementation and tests

- `crates/replay3do-core/src/bus.rs:944-948`: added the `nvram_index` branch
  to `write16_inner`, writing `value as u8` and incrementing
  `stats.nvram_accesses`, matching the byte/word NVRAM store semantics and
  marking `nvram.dirty`.
- `crates/replay3do-core/src/bus.rs:1090`: new regression test
  `nvram_halfword_writes_reach_the_same_cells_as_other_widths` asserting:
  halfword write reaches the NVRAM cell and marks it dirty; byte, halfword
  and word reads agree; the hardware window mirror sees the write; byte and
  word writes to the same cell are visible through halfword reads;
  `stats.nvram_accesses` counts every NVRAM access; and a write to
  `DIAG_BASE` above the NVRAM window does not disturb it.

Validation (all in `/tmp/r19s19/b-hw`):

| Command | Result |
|---|---|
| `cargo test -p replay3do-core --lib nvram_halfword_writes_reach_the_same_cells_as_other_widths` | 1 passed, 0 failed |
| `cargo test -p replay3do-core` | 254 passed, 0 failed (baseline 253 + 1 new) |
| `cargo fmt --all -- --check` | clean |
| `cargo test -p replay3do-clio -p replay3do-dsp -p replay3do-madam --lib` (inventory baseline) | 31 + 47 + 64 passed, 0 failed |

No workspace-wide test was run during inventory (as scoped); no
BIOS/game/RAM verification is claimed for this round.

## 4. Ranked Alpha gaps

| Rank | Gap | Status / evidence | Why ranked here |
|---|---|---|---|
| 1 | DSP `BRCONDTAB` conditional branches and `REGCONV`/`RMAP` register-file mapping | PARTIALLY, `dsp/src/lib.rs:433-458`, `:494-497`; `KI-001`, `HW-DSP-001` | Highest BGM/SFX value, but encodings explicitly unconfirmed in-repo; needs hardware/reference evidence before implementation |
| 2 | Controller SPORT serial shift-register timing and START/P/X→player-bus wire mapping (including `PAD_X/Y/Z`) | PARTIALLY, `input.rs:64-89`, `:165-179`; `KI-005`, `COMPATIBILITY.md` | Blocks real-game input fidelity; current wire mapping documented as unconfirmed, no `pbus.txt` in-repo |
| 3 | VCNT phase / line-accurate DMA scheduler and PAL field model | PARTIALLY/UNVERIFIED, `clio/src/lib.rs:499-526`, `madam/src/lib.rs:86-90`; `KI-006`, `docs/integration-round26.md` §5.3/§6 | Observed first instruction divergence (VCNT wrap) and boot backlog; hardware-correct phase not established |
| 4 | MADAM register-driven CLUT DMA (`REG_PLUTDATA`) and remaining CEL transparency modes | PARTIALLY, `madam/src/lib.rs:625`, `:1864-1874`; `KI-003`, `KI-004` | Graphics correctness gap; register semantics not specified in-repo |
| 5 | CD-ROM 24-bit READ sector count (pacing now present but adoption not re-verified) | PARTIALLY, `cdrom.rs:1208-1224`; `docs/license-audit.md` §16.11.3, §16.12 | Reference-observed; previous adoption regressed Boot ROM with unpaced delivery; needs real-BIOS re-verification |
| 6 | CD-ROM command-completion / read-error interrupt semantics | PARTIALLY/UNVERIFIED, `KI-029`, `docs/phase2-r5-ledger.md` CR-R4-11 | Semantics unproven; naive injection previously rejected |
| 7 | Documentation drift in `KNOWN_ISSUES.md` (`KI-003`, `KI-020`, `KI-025`, `KI-034`) | Docs stale vs code at this base (see §1) | Low risk, no product defect; recommended doc-only follow-up |
