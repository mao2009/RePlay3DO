# Phase 2 Round 22 — Worker B (Alpha hardware implementation)

Worktree: `/tmp/r19s19/b22-hw`
Branch: `phase2/r22-b-hw`
Base: `33015611d959acd45cc6808774728f63dbce5a98`
Scope: one spec-clear hardware/MMIO consistency improvement (no inventory redo, no boot-fix files touched for Worker A).

## 1. Ranked gaps checked (no re-inventory)

Task-ranked gaps (R19B order): (1) DSP BRCONDTAB conditional branches + REGCONV/RMAP regfile mapping; (2) SPORT serial timing + PAD_X/Y/Z wire mapping; (3) VCNT phase/line DMA; (4) MADAM REG_PLUTDATA CLUT DMA + CEL transparency; (5) CD-ROM 24-bit READ count adoption risk; (6) CD-ROM completion/error interrupt semantics.

### Gap (1) — not spec-clear in-repo (checked first, per method)

- `knowledge/HW-DSP-001.md` is `status: draft` / `kind: uncertain` and explicitly records open questions: "What is the exact BRCONDTAB condition encoding for conditional branches?" and "register-file mapping..." (`knowledge/HW-DSP-001.md:5-13`). It states "These are recorded as open questions instead of being guessed."
- `crates/replay3do-dsp/src/lib.rs:48-49` notes conditional branches (`BRCONDTAB`) and register-file mapping (`REGCONV`/`RMAP`) are not implemented; `:432-435` counts register-file formats 0-3/5 as unsupported because `REGCONV`/`RMAP` are not modelled; `:494-497` counts conditional-branch control codes 24..=31 as unsupported because `BRCONDTAB` is not modelled.
- No BRCONDTAB/REGCONV/RMAP encoding spec found in `knowledge/`, `docs/`, `ARCHITECTURE.md`, or `COMPATIBILITY.md` (searched repo). Per task method, no encoding was invented and implementation was not attempted.

### Pivot (spec-clear in-repo)

Gaps (2)-(6) likewise lack concrete in-repo register/bit-level semantics needed for a safe implementation (SPORT timing/wire mapping unconfirmed in `COMPATIBILITY.md`/`core/src/input.rs`; VCNT phase/line DMA unverified; `REG_PLUTDATA` has no in-repo register-level spec and is an empty stub at `madam/src/lib.rs:625`; CD-ROM 24-bit READ count is intentionally not adopted because it deadlocks Boot ROM per `core/src/cdrom.rs` READ comment; CD-ROM completion/error interrupt semantics unproven / naive injection previously rejected per R19B/KI-029).

I selected one spec-clear MMIO contract bug in the CLIO/XBUS window with the same evidence class used by R20B (CR-07 sub-word lane/RMW contract + confirmed memory-map access).

## 2. Chosen improvement

**XBUS non-FIFO CD-ROM device-register sub-word writes now use big-endian lane RMW (same MMIO contract as other CLIO/MMIO registers).**

### Spec / contract evidence

- `knowledge/HW-3DO-001.md:5,8` — confirmed spec: "Any CPU access..." mapping for the 3DO address space (except BIOS overlay rule); `:28` maps `0x03400000..0x034FFFFF` as "CLIO; XBUS CD-ROM at +0x500..0x600".
- `docs/verification.md:148` — CR-07: "FIXED sub-word lanes and RMW side effects" (general MMIO contract).
- `crates/replay3do-core/src/bus.rs:926-942` / `:995-1014` (read paths) already extract the addressed big-endian byte/halfword for non-FIFO XBUS CD-ROM registers (`0x500..0x600` excluding FIFO windows), with comments stating "Non-FIFO CD registers are 32-bit words: extract the addressed byte/halfword (big-endian)".
- `crates/replay3do-core/src/bus.rs:895-902` / `:1006-1013` (CLIO non-XBUS write paths) already perform big-endian RMW for 8/16-bit writes.

### Bug (before)

In `write8_inner` and `write16_inner`, the 0x034 XBUS branch handled FIFO windows (`0x580..0x5BF`, `0x5C0..0x5FF`) as byte pushes, but handled non-FIFO XBUS device registers (`0x500..=0x53F` select, `0x540..=0x57F` poll) by calling `cdrom.write(off & !3, value, &mut self.media)` with the raw narrow value and no lane merge. This meant a sub-word write to a non-canonical lane was interpreted as a raw register value:

- select (`0x500`) is a plain 32-bit latch (`Cdrom::write` stores `self.selected = value`), so a high-lane byte/halfword write clobbered the whole latch instead of merging the addressed lane.
- poll (`0x540`) has write side effects (`write_poll`: bit 3 local reset, bit 7 power-on clear, low-nibble latch). A raw narrow value from a non-low-byte lane could spuriously trigger reset / alter the low nibble (demonstrated by the new test).

Reads were already lane-correct; only the write side was inconsistent.

### Fix

- `crates/replay3do-core/src/bus.rs` `write8_inner` (XBUS non-FIFO branch, now around `:890-899`): perform big-endian byte-lane RMW (`read -> merge -> write`) for non-FIFO XBUS device registers, matching the existing CLIO RMW contract.
- `crates/replay3do-core/src/bus.rs` `write16_inner` (XBUS non-FIFO branch, now around `:1001-1010`): perform big-endian halfword-lane RMW for non-FIFO XBUS device registers.

No FIFO behavior changed (`0x580` command / `0x5C0` param remain byte pushes). No NVRAM/diag code was touched. No other crate files were changed.

## 3. Tests

New regression test (in owning crate, `replay3do-core`):

- `bus::tests::xbus_non_fifo_cdrom_register_subword_writes_use_big_endian_rmw` (`crates/replay3do-core/src/bus.rs`): proves (a) sub-word writes to XBUS select (`CLIO_BASE+0x500`) merge into the addressed big-endian byte/halfword lane without clobbering other bytes; (b) a high-byte write to XBUS poll (`CLIO_BASE+0x540`) is merged into the MSB lane and does not trigger spurious `POLL_RESET` / does not corrupt the poll low-nibble latch. The poll case fails before this fix (raw 0x08 would be interpreted as reset).

## 4. Validation

| Command | Result |
|---|---|
| `cargo test -p replay3do-core --lib xbus_non_fifo_cdrom_register_subword_writes_use_big_endian_rmw -- --nocapture` | PASS (1 passed, 0 failed) |
| `cargo test -p replay3do-core --lib` | PASS (257 passed, 0 failed; baseline 256 + 1 new) |
| `cargo fmt --all -- --check` | PASS (no output) |

Not run: workspace-wide tests/clippy, BIOS/game/RAM boot verification, cross-crate integration beyond replay3do-core. No other crates changed.

## 5. Residual gaps / notes

- Ranked gap (1) DSP BRCONDTAB/REGCONV/RMAP: remains unimplemented; in-repo spec is explicitly draft/open-question (`knowledge/HW-DSP-001.md`), so no encoding was guessed.
- Gap (2) SPORT serial timing + PAD_X/Y/Z wire mapping: remains unconfirmed (`COMPATIBILITY.md`, `core/src/input.rs` comments); no in-repo wire/timing spec.
- Gap (3) VCNT phase/line DMA: remains unverified (`KI-006`, integration-round26 VCNT divergence notes).
- Gap (4) MADAM `REG_PLUTDATA` CLUT DMA + CEL transparency modes: `REG_PLUTDATA` has no in-repo register-level spec (stub remains); CEL transparency gaps not covered by a spec-clear register definition.
- Gap (5) CD-ROM 24-bit READ count adoption: reference-observed but intentionally not adopted because it deadlocks the Boot ROM with current pacing/model (see `core/src/cdrom.rs` READ comment); needs real-BIOS re-verification before adoption.
- Gap (6) CD-ROM completion/error interrupt semantics: unproven; naive injection previously rejected.
- This fix covers XBUS non-FIFO register *writes* (0x500 select / 0x540 poll). FIFO byte pushes (0x580/0x5C0) are intentionally unchanged. No claim about other unmodelled XBUS devices/register side effects.
