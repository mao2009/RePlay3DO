# Phase 2 Round 20 Worker B — CR19-02 NVRAM semantics verification + one internal-contract-consistent Alpha HW improvement

Worktree: `/tmp/r19s19/b20-hw`, branch `phase2/r20-b-hw`, base
`0b2e85166b06b09004343964e395898d3b416c5b` (which already contains the R19B
NVRAM halfword-write fix `37a46ab`). Scope: CR19-02 NVRAM halfword-semantics
verification (all seven items) and one internal-contract-consistent Alpha HW improvement in the
0x031 NVRAM/diagnostic periphery. No other worktree, PR19, or Worker A file
was touched. Worker A's likely surface (`machine.rs` SWI/scheduler, CPU SWI,
`debugger.rs`, `replay3do-trace`) was not modified.

Spec basis (in-repo only): `ARCHITECTURE.md` (memory map "NVRAM window
(`+0x40000`), diagnostic port"; "The ARM60 is big-endian (BE-32); all
multi-byte memory accesses use big-endian byte order"), `knowledge/HW-3DO-001.md`
(0x03100000..0x031FFFFF NVRAM window and diagnostic port; "Any CPU access" is
mapped), `docs/verification.md` CR-07 ("FIXED sub-word lanes and RMW side
effects"), `docs/phase2-r19-b-ledger.md` (R19B NVRAM finding), and the existing
bus/NVRAM code + tests. No external emulator source was read or copied.

## 1. CR19-02 verdicts (per item)

### (a) 8/16/32-bit consistency (cell select `>>2`, low-byte store) — documented/existing contract or defect?

**VERIFIED as existing consistent contract; exact byte-lane hardware mapping is
UNVERIFIED (not a proven in-repo inconsistency).**

Evidence:
- `bus.rs::nvram_index` (`bus.rs:343-347`) selects one 32 KiB cell by word slot:
  `((addr - NVRAM_BASE) >> 2) & (NVRAM_SIZE - 1)`, for the 256 KiB window
  `NVRAM_BASE..NVRAM_BASE + 0x40_000`. All four byte offsets within a word slot
  collapse to the same cell (low 2 bits discarded).
- Reads: `read8_inner`/`read16_inner`/`read_word_inner` all return
  `self.nvram.read(i) as u32` for an NVRAM index (`bus.rs:505-507`, `:842-844`,
  `:912-915`), so all widths observe the same cell value.
- Writes: `write8_inner`/`write16_inner`/`write_word_inner` all store
  `self.nvram.write(i, value as u8)` and increment `stats.nvram_accesses`
  (`bus.rs:789-793`, `:888-892`, `:974-978`), so all widths store the low byte
  of the written value.
- Consistency across widths is pinned by existing
  `bus::tests::nvram_halfword_writes_reach_the_same_cells_as_other_widths`
  (`bus.rs:1120`) and by new
  `bus::tests::nvram_word_slot_neighbors_boundary_and_reads_stay_clean`
  (`bus.rs:1146`, odd halfword address / same-slot aliasing).
- Spec gap: `HW-3DO-001` defines the window but not byte-lane wiring;
  `ARCHITECTURE.md` states BE-32 for multi-byte accesses generally but does not
  define NVRAM as a normal byte-addressable RAM. R19B already recorded this as
  UNVERIFIED ("exact byte-lane hardware mapping of the 32 KiB window / all
  access widths use the low data byte of the addressed word consistently"; no
  in-repo spec defines the byte-lane wiring). No in-repo spec contradicts the
  low-byte word-slot contract, so this is not a proven defect.

### (b) Byte order per width

**VERIFIED as consistent with the existing word-slot/low-byte contract;
BE-32 lane-extracted byte addressing within a word slot is NOT the implemented
contract and is NOT specified in-repo.**

Evidence:
- The implemented contract is "one byte cell per word slot, selected by `>>2`;
  value is the low byte of the bus value". This means word/halfword/byte stores
  all commit `value as u8` and reads all return that cell byte zero-extended,
  regardless of the byte lane address (see (a) line refs). This is internally
  consistent across 8/16/32.
- For normal RAM/MMIO registers the code *does* use BE-32 lane extraction
  (e.g. `read8_inner` RAM path returns `ram[addr]`; MMIO byte lane uses
  `(w >> ((3 - (addr & 3)) * 8)) & 0xFF`, `bus.rs:823-840`; halfword uses
  `addr & 2` shift, `bus.rs:901-911`). NVRAM deliberately differs because it is
  modelled as a word-addressed 32 KiB image (`Nvram` stores `Vec<u8>` indexed by
  cell, `nvram.rs:9-101`), not a byte lane inside a 32-bit RAM word.
- No in-repo spec states that NVRAM byte lanes must be individually addressable
  as distinct bytes within one 32-bit slot. HW-3DO-001 says "NVRAM window";
  ARCHITECTURE says "NVRAM window (`+0x40000`)". Verdict: no proven byte-order
  inconsistency against in-repo spec.

### (c) Mirror window +0x40000 wrapping

**VERIFIED.**

Evidence:
- Window bounds: `nvram_index` accepts only
  `NVRAM_BASE..NVRAM_BASE + 0x40_000` (`bus.rs:344-345`), so the NVRAM window
  is 256 KiB at `0x03140000..0x03180000` and does not include `DIAG_BASE`
  (`0x03180000`, the first address past the window).
- 32 KiB image wrapping inside that window is `& (NVRAM_SIZE - 1)` after `>>2`
  (`bus.rs:345`), so the 32 KiB image repeats 8 times across the 256 KiB window.
- Existing test `nvram_halfword_writes_reach_the_same_cells_as_other_widths`
  (`bus.rs:1132`) asserts mirror read at `base + 0x2_0000` sees a write.
- New test `nvram_word_slot_neighbors_boundary_and_reads_stay_clean`
  (`bus.rs:1159-1165`) asserts mirror reads at `base + 0x2_0000` and
  `base + 0x2_0004` for two different cells, and the last-slot mirror
  (`base + 0x1_FFFC` mirrors `NVRAM_BASE + 0x3_FFFC`).
- Boundary below window remains unmapped by existing contract:
  `bus::tests::unmapped_reads_return_open_bus_and_are_counted` (`bus.rs`
  unmapped-read test) asserts `0x0310_0000` is below the NVRAM window and the
  diagnostic port and returns `UNMAPPED_READ`; new diag test also asserts
  byte/halfword reads at `0x0310_0000` return unmapped `0xFF/0xFFFF`.

### (d) Boundary/unaligned access existing contract (`addr&1`, `addr&3` paths in bus layers above `*_inner`)

**VERIFIED for existing contract; no proven inconsistency.**

Evidence:
- Word access alignment above inner: `read_word`/`write_word` call
  `read_word_inner`/`write_word_inner` (`bus.rs:481-502`, `:746-772`);
  both inner functions force-align with `let addr = addr & !3;` (`bus.rs:505`,
  `:773`). `effective_access_address` (`bus.rs:118-124`) documents the same
  contract: "ARM60 word accesses ignore address bits [1:0]..." and is used by
  access-log old-value capture (`bus.rs:436`).
- Byte/halfword bus trait methods (`Bus::read8/write8/read16/write16`,
  `bus.rs:1000-1025`) delegate directly to `*_inner` with no extra alignment.
  This is the existing contract (sub-word accesses carry their address).
- For NVRAM specifically, `nvram_index` uses `>>2`, so `addr&1/addr&3` do not
  change cell selection (all four byte offsets of a word slot map to one cell).
  The new test writes a halfword at `base + 1` (odd byte offset within the
  slot) and reads back at `base` and `base + 3` (`bus.rs:1153-1158`), pinning
  this contract.
- Cross-word-slot unaligned halfword spanning two slots is not specially
  handled (the code selects the slot of `addr` only). No in-repo spec defines
  that case for the NVRAM window; normal RAM would read two bytes, but NVRAM is
  word-slot addressed by existing contract. Recorded as residual/UNVERIFIED, not
  a defect.

### (e) Dirty flag + `stats.nvram_accesses` counting uniformity

**VERIFIED.**

Evidence:
- Dirty flag is set only by `Nvram::write` (`nvram.rs:95-102` sets
  `self.dirty = true`); `Nvram::read` does not mutate dirty (`nvram.rs:88-93`).
- Every NVRAM bus access path increments `stats.nvram_accesses` exactly once on
  the NVRAM-index hit: read8/read16/read32 at `bus.rs:821`, `:913`, `:506`;
  write8/write16/write32 at `bus.rs:865`, `:975`, `:790`.
- Existing `nvram_halfword_writes_reach_the_same_cells_as_other_widths`
  (`bus.rs:1139`) asserts total `nvram_accesses == 9` across mixed 8/16/32
  reads+writes and confirms a DIAG write does not disturb NVRAM.
- New `nvram_word_slot_neighbors_boundary_and_reads_stay_clean`
  (`bus.rs:1171-1176`) asserts reads (`read8`, `read16` at odd offset,
  `read32`) do not set `nvram.dirty`.
- `Nvram` persistence tests (`nvram.rs` tests) confirm dirty/clean save
  behavior (`save_if_dirty_only_writes_when_dirty`).

### (f) Persistence path bus -> machine `save_if_dirty` -> file

**VERIFIED (existing tests/code).**

Evidence:
- `Nvram::save_if_dirty` writes only when dirty and a path exists
  (`nvram.rs:80-87`); `Nvram::save` writes exactly one full 32 KiB image
  (`nvram.rs:62-78`) and clears dirty.
- `Machine::save_nvram_if_dirty` delegates to `bus.save_nvram_if_dirty()`
  (`machine.rs:865-881`) and records a checksum-only trace event on success.
- `machine::tests::nvram_persistence_records_a_checksum_not_contents`
  (`machine.rs:1225`) proves bus NVRAM mutation -> `save_nvram_if_dirty` ->
  file/checksum trace event (CRC32, not raw contents) and that the persisted
  value is present.
- `nvram.rs` tests cover missing/short/oversized load, save-always-full-image,
  and save-if-dirty-only-when-dirty.
- Not verified here (and not claimed): atomic file replacement on crash
  (R19B noted `std::fs::write` is used; no in-repo spec requires atomic
  replacement).

### (g) Neighboring-cell non-destruction

**VERIFIED.**

Evidence:
- New `nvram_word_slot_neighbors_boundary_and_reads_stay_clean`
  (`bus.rs:1148-1153`) writes cells 0/1/2 (`base`, `base+4`, `base+8`) with
  distinct values and asserts each retains its own value after neighbor writes.
- New test also checks a non-zero-slot mirror (`base + 0x2_0004` returns cell 1)
  and last-slot mirror (`base + 0x1_FFFC`) to ensure wrapping selects the
  intended cell without disturbing neighbors.

## 2. Chosen HW improvement (one internal-contract-consistent item)

**Implemented: 0x031 diagnostic-port sub-word (8/16-bit) read/write access,
matching the existing word-path contract.**

### Rationale / why this item

- R19B ranked gaps 1-6 are explicitly unconfirmed/unspecified in-repo
  (DSP BRCONDTAB/REGCONV/RMAP — `HW-DSP-001` open question; SPORT serial
  timing/wire mapping — `KI-005`/`COMPATIBILITY.md` unconfirmed; VCNT phase —
  `KI-006`/integration round 26 unverified; MADAM `REG_PLUTDATA`/transparency
  modes — no in-repo register-level spec; CD-ROM 24-bit sector count/regression
  risk; CD-ROM interrupt semantics unproven). I did not invent those.
- The diagnostic port is in the same 0x031 periphery as the NVRAM window and is
  spec-clear in-repo: `ARCHITECTURE.md` memory map names "NVRAM window
  (`+0x40000`), diagnostic port" at `0x03100000..0x031FFFFF`; `HW-3DO-001`
  states the same range and "Any CPU access" mapping; `docs/verification.md`
  CR-07 records "FIXED sub-word lanes and RMW side effects" as the general
  MMIO contract.
- Concrete inconsistency (proven by code): `read_word_inner`/`write_word_inner`
  handled `DIAG_BASE` (`bus.rs:505-507`/`:779-785`), but `read8_inner`,
  `read16_inner`, `write8_inner`, and `write16_inner` had no 0x031/DIAG handling
  after the `nvram_index` miss. As a result, byte/halfword reads from the diag
  port fell through to unmapped-read (`0xFF/0xFFFF`, counted as unmapped), and
  byte/halfword writes were silently dropped (no `diag_out` push), unlike word
  access and unlike the NVRAM sub-word paths fixed in R19B.
- The existing R19B NVRAM test's `write16(DIAG_BASE, 0x9999)` line was only
  proving "NVRAM unaffected" because the halfword diag write was silently
  dropped; after this fix it also exercises the real diag-port halfword path
  while preserving the NVRAM non-disturbance assertion.

### Implementation

- `crates/replay3do-core/src/bus.rs` `read8_inner`: added `0x031` arm returning
  the last diag byte (zero-extended) for `addr >= DIAG_BASE`, else unmapped-read
  for the 0x031 gap below NVRAM.
- `crates/replay3do-core/src/bus.rs` `read16_inner`: same 0x031/DIAG handling.
- `crates/replay3do-core/src/bus.rs` `write8_inner`: added `0x031` arm pushing
  the low byte to `diag_out` (same 4096-byte cap as existing word/MADAM-ID
  paths) for `addr >= DIAG_BASE`; no-op for 0x031 gap below NVRAM, preserving
  existing unmapped-write stat behavior.
- `crates/replay3do-core/src/bus.rs` `write16_inner`: same 0x031/DIAG handling.

No other files changed. No Worker A files touched.

### Tests

- New `bus::tests::diag_port_subword_accesses_match_word_contract`
  (`bus.rs:1178`): word write/read establishes baseline; halfword+byte writes
  append low bytes; byte/halfword/word reads return the last diag byte
  zero-extended (consistent with existing word read contract); reads below
  DIAG/NVRAM window remain unmapped.
- New `bus::tests::nvram_word_slot_neighbors_boundary_and_reads_stay_clean`
  (`bus.rs:1146`): CR19-02 gap coverage for neighboring-cell non-destruction,
  odd halfword address same-slot selection, 32 KiB mirror wrapping, last-slot
  boundary+mirror, and reads-not-dirty.
- Existing `bus::tests::nvram_halfword_writes_reach_the_same_cells_as_other_widths`
  (`bus.rs:1120`) still passes (its DIAG halfword write now reaches diag port but
  still does not disturb NVRAM).

## 3. Validation

| Command | Result |
|---|---|
| `cargo test -p replay3do-core --lib nvram_halfword_writes_reach_the_same_cells_as_other_widths -- --nocapture` | PASS (1 passed, 0 failed) |
| `cargo test -p replay3do-core --lib nvram_word_slot_neighbors_boundary_and_reads_stay_clean -- --nocapture` | PASS (1 passed, 0 failed) |
| `cargo test -p replay3do-core --lib diag_port_subword_accesses_match_word_contract -- --nocapture` | PASS (1 passed, 0 failed) |
| `cargo test -p replay3do-core --lib` | PASS (256 passed, 0 failed; baseline 254 + 2 new) |
| `cargo fmt --all -- --check` | PASS (no output) |

NOT RUN (honest): workspace-wide tests, clippy, BIOS/game/RAM boot verification,
cross-crate integration beyond replay3do-core. Not required by task and no other
crates were changed.

## 4. Residual gaps

- **NVRAM byte-lane hardware mapping remains UNVERIFIED**: no in-repo spec
  defines whether a real 3DO NVRAM device is byte-addressable within a 32-bit
  slot or word-slot/low-byte as currently modeled. Current behavior is
  internally consistent and unchanged.
- **Cross-word-slot unaligned halfword spanning two NVRAM word slots** is not
  specially defined; code selects the `addr` slot only. No in-repo spec
  requires different behavior.
- **0x03100000..0x0313FFFF write stat asymmetry**: reads in this gap are
  counted as unmapped (`unmapped_read`), but 8/16/32-bit writes in the 0x031
  branch/gap are silently dropped without incrementing `unmapped_writes` (same
  pre-existing contract across widths). Not changed to avoid stat behavior
  drift without a spec-driven reason.
- **Diagnostic port read is a single-byte latch model** (returns last byte
  zero-extended for all widths), consistent with existing word path; no in-repo
  spec defines lane extraction for this debug port.
- **NVRAM file replacement is not atomic** (`std::fs::write`, `nvram.rs:75`);
  no in-repo spec requires atomic replacement (R19B residual).
- R19B ranked gaps 1-6 remain open/unspecified for implementation (DSP
  BRCONDTAB/REGCONV/RMAP, SPORT timing/wire mapping, VCNT phase/DMA scheduler,
  MADAM REG_PLUTDATA/transparency modes, CD-ROM 24-bit sector count adoption
  risk, CD-ROM interrupt semantics).
