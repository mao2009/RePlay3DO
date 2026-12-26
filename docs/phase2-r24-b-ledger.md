# Phase 2 Round 24 Worker B Ledger

Branch: `phase2/r24-b-quality2`
Base: `59adfdd99c21749df292329198f4ed603fd950c7` (R23 integration)
Scope owned: `crates/replay3do-core/src/nvram.rs` (+ tests). No `cdrom.rs`/`bus.rs` product code edited.
Time-box: ~40 min (bounded). No push/PR/merge.

## Context read

- `docs/phase2-r23-b-ledger.md` (R23 B verdicts/contracts)
- `docs/phase2-r23-supervisor-ledger.md` (R23 supervisor verdicts/gates)
- `crates/replay3do-core/src/nvram.rs` (full)
- `crates/replay3do-core/src/bus.rs` (XBUS/NVRAM routing + targeted tests, read-only)
- `crates/replay3do-core/src/cdrom.rs` (`rmw_base`/`write_poll`/poll latch, read-only)

## CR verdicts

### CR23-01 — oversized NVRAM save protection (MEDIUM candidate)

**Verdict:** proven defect (real data-loss on guest-write save path); fixed minimally.

**Trace (code + test):**
- `Nvram::load()` reads at most `NVRAM_SIZE` bytes (`take(NVRAM_SIZE as u64).read_to_end()`), resizes to 32 KiB, and sets `data` to that 32 KiB window only. Bytes beyond 32 KiB are never mapped into `data` (no unbounded allocation; existing contract). The existing `oversized_content_image_is_preserved_not_formatted` test asserted only first-32KiB preservation.
- On load of an oversized content image, `is_initialized()` is false for the non-DiscLabel pattern and `clearly_uninitialized` is false (not missing/empty/regular-size-zero), so load preserves the 32 KiB window (no auto-format). `dirty` is false.
- A guest write (`Nvram::write()`) marks `dirty = true`.
- Real save paths: `Machine::save_nvram()` -> `Nvram::save(path)` (`crates/replay3do-core/src/machine.rs:855`); `Machine::save_nvram_if_dirty()` -> `Nvram::save_if_dirty()` (`machine.rs:873`); `save_if_dirty()` -> `save(self.path)` (`nvram.rs`). Libretro calls `save_nvram_if_dirty()` (`crates/replay3do-libretro/src/lib.rs:267,731`). CLI calls `save_nvram_if_dirty()` (`crates/replay3do-cli/src/main.rs:611,684,1251`).
- Before fix, `save()` used `std::fs::write(path, &self.data)?;` which truncates/overwrites the whole file with exactly 32 KiB. Therefore `load(>32KiB content) -> guest write -> dirty -> save/save_if_dirty -> reload` silently destroyed every byte beyond 32 KiB. Confirmed by code inspection (`fs::write` truncates).

**Fix (least contract disruption):** added private `source_oversized: bool` (serde-skipped, default false) set only when load observed `source_len > NVRAM_SIZE`. `save()` now preserves tail bytes only when writing back to the *same* oversized source path (`self.source_oversized && self.path.as_deref() == Some(path)`): it writes the 32 KiB device window in place (`OpenOptions` create+write+truncate(false), seek 0, write_all 32 KiB, flush) without truncation. All other saves remain canonical `std::fs::write` of exactly 32 KiB (normal contract preserved). Saving to a different path writes a canonical 32 KiB image and clears the oversized-source association for the new path. No tail buffer is kept in memory (no unbounded allocation), no size-cap heuristic, no refusal of guest saves.

**Why this choice:** preserves the tail without violating the "at most 32 KiB read / no unbounded allocation" contract, does not refuse guest persistence, does not copy tail bytes to unrelated new paths, and leaves normal 32 KiB save behavior byte-identical/canonical.

**Regression tests added:**
- `oversized_content_save_preserves_tail_bytes` — oversized content (32 KiB pattern + 4096-byte tail) load -> guest write -> `save_if_dirty()` (real auto-persist path) -> raw file asserts: file length preserved (32 KiB + 4096), untouched device bytes preserved, guest write persisted, tail bytes beyond device window preserved exactly; reload confirms 32 KiB device window.
- Existing `oversized_content_image_is_preserved_not_formatted` kept (still passes).

**Residual risk:** a save to a *different* explicit path does not copy the out-of-window tail (it writes a canonical 32 KiB image); this avoids inventing ownership of unrelated file tails. The original source file is not modified in that case.

### CR23-02 — short all-zero NVRAM

**Verdict:** non-issue / spec-consistent behavior (conservative contract). No product code change; code-doc + tests added.

**Matrix (actual behavior, verified by code + tests):**

| case | source_len | initialized? | all_zero? | clearly_uninitialized? | result |
|---|---:|:---:|:---:|:---:|---|
| missing | None | no | (zeroed) | yes (missing) | auto-formatted |
| empty (0 B) | 0 | no | yes | yes (empty) | auto-formatted |
| 1-byte zero | 1 | no | yes | no (size anomaly) | preserved (not formatted) |
| short-zero (128 B) | 128 | no | yes | no (size anomaly) | preserved (not formatted) |
| regular-size-zero (32 KiB) | 32768 | no | yes | yes (regular+zero) | auto-formatted |
| oversized-zero (32 KiB+512) | 33280 | no | yes | no (size anomaly) | preserved (not formatted) |
| short-content ([1,2,3]) | 3 | no | no | no | preserved (not formatted) |

**Contract (defensible):** only missing, empty, and regular-size (exactly 32 KiB) all-zero images are treated as clearly-uninitialized blank media and auto-formatted. Any other size is a size anomaly (possibly truncated/corrupt/foreign), so even all-zero content is preserved conservatively rather than guessed as a fresh NVRAM. This matches R23's "safe-side preservation" decision and avoids destroying ambiguous images.

**Evidence:** existing tests cover missing/empty/regular-size-zero/short-content/oversized-content. Added `one_byte_zero_is_preserved_not_formatted`, `short_all_zero_image_is_preserved_not_formatted`, `oversized_all_zero_image_is_preserved_not_formatted`. Load() doc comment updated to state the size-anomaly rule explicitly.

**No code change** to auto-format selection (and no expansion of auto-format).

### CR23-03 — XBUS RMW contract (READ-ONLY audit)

**Verdict:** R23 fix (CR22-03) holds for the tested/proven cases; one genuine residual latch-gap found by code proof (not fixed here; out of owned scope).

**Audit (code):**
- 8/16-bit non-FIFO XBUS writes (`bus.rs` write8/write16, 0x500..0x600 excluding FIFOs): merge lane into `cdrom.rmw_base(off & !3)` then `cdrom.write(off & !3, merged, media)`. Uses latch-only base, not dynamic `read()`.
- 32-bit non-FIFO XBUS writes: direct full-word `cdrom.write()` (no RMW).
- FIFO 0x580..0x5BF / 0x5C0..0x5FF: byte-wide for all widths; 8/16/32-bit writes push one low byte (`write_command`/`write_param`), reads pop one byte (`read_status_byte`/`read_data_byte`), never RMW-merged. 16-bit read comment/behavior is byte-wide.
- `Cdrom::rmw_base()` (`cdrom.rs`): select 0x500 returns `self.selected` latch; poll 0x540 returns `self.poll & 0x07` (enable latch bits only), excluding reset bit 3, power-on bit 7, and read-only condition bits.
- `Cdrom::write_poll()`: bit 3 triggers reset when set in value (and is latched via `new_poll = (self.poll & POLL_POWER_ON) | (value & 0x0F)`); bit 7 write-1-clears power-on (`self.poll &= !POLL_POWER_ON`) and is preserved from existing `self.poll` otherwise; condition bits are read-only (computed by `poll_value()`).

**R23 protections re-verified by tests:** reset not re-triggered by upper-byte/upper-halfword RMW; power-on not cleared by upper-lane RMW; explicit LSB write with bit 7 still clears power-on; select latch preserved across poll RMW; subword lane merges/read-after-write consistent; response FIFO survives non-FIFO RMW; data FIFO survives non-FIFO RMW. (Existing tests, all pass.)

**Genuine gap (evidence, no product edit):** *Latched poll reset bit 3 is dropped by unrelated subword RMW.* Because `rmw_base()` masks out bit 3 (to avoid re-triggering reset) and `write_poll()` latches bit 3 from the incoming `value & 0x0F` (not from existing `self.poll`), an upper-byte/upper-halfword (or any subword write not targeting the low nibble containing bit 3 as an explicit set) merges `poll & 0x07` and therefore writes back a value with bit 3 = 0; `write_poll()` then clears bit 3 from the latch. `poll_value()` would otherwise report bit 3 as latched (it returns `self.poll & (POLL_POWER_ON | 0x0F)`), and the code comment states "The bit is also kept in the latch (the reference reads it back)". Impact: loss of latched-reset visibility/state after unrelated subword poll writes; no spurious reset occurs (the R23 fix's main safety property holds). Power-on bit 7 is *not* affected by the same pattern because `write_poll()` preserves POLL_POWER_ON from `self.poll` when bit 7 is not explicitly set. Recommended follow-up (cdrom.rs/bus.rs owner): preserve bit 3 in the latch without re-triggering reset on RMW (e.g. distinguish "command trigger" from "latched readback" for bit 3, or re-latch existing bit 3 when the write did not target the low nibble / did not explicitly set it), with a regression asserting latch-readback after upper-lane RMW.

**No cdrom.rs/bus.rs product code changed.**

### CR23-05 — dirty contract (LOW)

**Verdict:** non-issue / contract confirmed as-is. No product behavior change.

**Confirmed semantics (code + tests):**
- `Nvram::new()` formats then leaves `dirty == false` (`format()` does not set dirty; comment "Do not mark dirty: formatting is initialization, not a guest save.").
- `Nvram::load()` sets `dirty = false` for all paths (missing/empty/regular-size-zero auto-formatted; preserved content images; oversized preserved). Existing tests assert `!nvram.dirty` across missing/empty/regular-size-zero/short-content/oversized-content/oversized-all-zero/short-all-zero/one-byte-zero cases.
- Guest writes (`write()` / `fill()`) set `dirty = true`.
- `format()` does not mark dirty.
- `save()` clears dirty and records path; `save_if_dirty()` is the only auto-persist gate and writes only when dirty with a known path.

**FOLLOW_UP (transfer candidate, not a behavior change):** consider explicit dirty-contract documentation in a central NV persistence note (machine/libretro/CLI save points + "format is init, not guest save") and a test name/contract index entry; low value, no boot/runtime impact. No in-repo tracking issue created (no existing issue reference found in owned files; this ledger is the record).

## Regression verification (R23 protections)

- `cargo test -p replay3do-core --lib nvram -- --nocapture` — **23 passed, 0 failed** (includes 4 new CR23 tests + all existing nvram/bus/machine nvram-filter tests; R23 baseline was 18 passed for same filter).
- `cargo test -p replay3do-core --lib xbus -- --nocapture` — **22 passed, 0 failed**.
- `cargo test -p replay3do-core --lib bus::tests -- --nocapture` — **55 passed, 0 failed**.
- `cargo test -p replay3do-core --lib cdrom::tests -- --nocapture` — **68 passed, 0 failed**.
- `cargo fmt -p replay3do-core -- --check` — clean after `rustfmt` on owned file.

## Files changed

- `crates/replay3do-core/src/nvram.rs` (CR23-01 fix + CR23-02 contract docs + CR23-01/02 tests)
- `docs/phase2-r24-b-ledger.md` (this ledger)

## Residual risks / follow-ups

- CR23-01: tail preserved only for save-back to the same oversized source path; explicit save-to-new-path writes canonical 32 KiB (no tail copy). Acceptable by "device window owns 32 KiB" contract.
- CR23-03: latched poll reset bit 3 can be dropped by unrelated subword RMW (code-proven; tests don't cover). Needs cdrom.rs/bus.rs owner fix + regression; not edited here.
- CR23-05: dirty semantics are unchanged and boot-irrelevant; doc/test index follow-up only.

## Open questions for supervisor

- Confirm the CR23-01 same-path-only tail-preservation rule is preferred over "always preserve tail on any in-place oversized target" (I chose same-path to minimize contract disruption and avoid copying unknown tails to new paths).
- Assign CR23-03 bit-3-latch-drop gap to the cdrom/bus owner (or next Worker B round) with a regression that reads poll latch after upper-lane RMW.
