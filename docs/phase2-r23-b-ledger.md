# Phase 2 Round 23 Worker B Ledger

Branch: `phase2/r23-b-hw`
Base: `64f1ca004fdd00e7c2c160765147f486262b6258`

## Scope

- `crates/replay3do-core/src/nvram.rs`
- `crates/replay3do-core/src/bus.rs` (XBUS RMW + targeted tests)
- `crates/replay3do-core/src/cdrom.rs` (`rmw_base()` only, minimal RMW fix support)
- No boot-path files touched (no cdrom command/FIFO behavior changes). No machine/libretro/CLI code changes required.

## Design choices

- **Preserve vs error (CR22-01/04):** chose **preservation** (return `Ok` with bytes preserved exactly) for any image that is not clearly-uninitialized and fails DiscLabel identification. This keeps CLI/machine/libretro callers safe without special-casing and avoids overwriting potentially real save data. Auto-format remains only for clearly-uninitialized images: (a) missing file, (b) empty file, (c) regular-size (32 KiB) all-zero image.
- **Identification vs structural validity (CR22-02):** `is_initialized()` remains the DiscLabel identification check (record type 1, five `Z` sync bytes, linked-mem structure 2). Added `is_structurally_sane()` as a light structural check (anchor/free fingerprints, anchor block counts, free-link consistency). A header-valid but structurally dubious image passes identification and is preserved (never auto-formatted); structural sanity is distinguished explicitly and tested.
- **Dirty (CR22-05):** no change in dirty semantics; `format()` still does not mark dirty. Auto-formatting of clearly-uninitialized images therefore does not make NVRAM dirty; preserved content images are also loaded clean. Only guest writes mark dirty.
- **Explicit format:** `Nvram::format()` remains available. `format_if_uninitialized()` was narrowed defensively to format only an all-zero unidentified image (no content-bearing image destruction); no automatic caller remains.

## CR verdicts

### CR22-01 / CR22-04 — NVRAM data protection redesign

**Verdict:** fixed.

- `Nvram::load()` now decides auto-format from source state + content, not from `is_initialized()` alone. Missing/empty/regular-size-all-zero are formatted; any content-bearing image that fails identification is preserved byte-for-byte (including short and oversized-truncated content images). Partial-header corruption (some magic, invalid structure) is preserved.
- Callers verified: `Machine::new()` uses `Nvram::load()` and propagates `Err` only on I/O; preserved images return `Ok` so no caller overwrite path is introduced. `save_if_dirty()` writes only when dirty; preserved loads are clean.
- Evidence: `short_content_image_is_preserved_not_formatted`, `oversized_content_image_is_preserved_not_formatted` (first 32 KiB byte-exact), `partial_header_corruption_is_preserved` (byte-exact), `preserved_content_image_reload_persists_guest_write`, `preserved_nvram_content_survives_guest_write_and_save_via_bus`.

### CR22-02 — structural validity distinction

**Verdict:** fixed (minimal/light-touch).

- Added `Nvram::is_structurally_sane()` (anchor fingerprint `0x855A_02B6`, anchor blockcount/headerblockcount 20, free fingerprint `0x7AA5_65BD`, free links to anchor). Identification and structural sanity are separate checks.
- Header-valid but structurally dubious images are preserved (load keeps them because identification passes; no auto-format path). Evidence: `header_valid_but_structurally_dubious_is_preserved` asserts identification true, structural sanity false, payload bytes preserved.

### CR22-03 — XBUS RMW side-effect verification

**Verdict:** real side-effect bug proven and fixed minimally.

- **Verification:** XBUS non-FIFO RMW (bus `write8/write16`) previously used `cdrom.read(off & !3, ...)` as the merge base. `Cdrom::read()` for 0x540 returns `poll_value()` which includes dynamic condition bits and, critically, the latched low nibble / power-on bit state. `write_poll()` treats bit 3 as reset command and bit 7 as write-1-to-clear power-on. Therefore an upper-lane RMW could re-trigger reset (if bit 3 latched) or clear power-on (if bit 7 read back set) by preserving stale read bits. 0x500 select read is side-effect free but still benefited from a latch-only base. FIFO 0x580/0x5C0 paths are already excluded from RMW (byte-push/byte-read), unchanged.
- **Fix:** added `Cdrom::rmw_base(offset)` returning write-latch state only (select = `selected`; poll = `poll & 0x07` enable-latch bits only, excluding reset bit 3 / power-on bit 7 / read-only condition bits). Bus XBUS non-FIFO RMW now merges against `rmw_base()`; FIFO paths unchanged.
- **Evidence/tests:** `xbus_poll_rmw_does_not_retrigger_reset_from_latched_bit` (latched reset + queued READ_ID response survives upper-byte/upper-halfword RMW), `xbus_poll_rmw_does_not_clear_power_on_from_readback_bit` (simulated power-on not cleared by upper-lane RMW; explicit LSB write with bit 7 still clears), `xbus_select_latch_preserved_across_poll_rmw_and_fifo_survives` (select latch preserved across poll RMW; subword lane merges/read-after-write consistent; response FIFO survives non-FIFO RMW), `xbus_data_fifo_survives_non_fifo_rmw_ops` (data FIFO bytes preserved after non-FIFO RMW). Existing `xbus_non_fifo_cdrom_register_subword_writes_use_big_endian_rmw` still passes.

### CR22-05 — dirty semantics

**Verdict:** preserved/minimal.

- Fresh/auto-formatted images are not dirty (`Nvram::new()`/`format()` do not set dirty). Preserved content loads are not dirty. `save_if_dirty()` remains the only persistence gate. No change needed.

## Tests run

- `cargo test -p replay3do-core --lib nvram -- --nocapture` — 18 passed, 0 failed (includes new nvram preservation cases + bus/machine nvram tests matching filter).
- `cargo test -p replay3do-core --lib xbus -- --nocapture` — 22 passed, 0 failed.
- `cargo test -p replay3do-core --lib bus::tests` — 55 passed, 0 failed.
- `cargo test -p replay3do-core --lib cdrom::tests` — 68 passed, 0 failed.
- `cargo fmt -p replay3do-core` — clean (no unrelated diffs).

## Residual risks / notes

- Preservation is byte-exact for the first 32 KiB read; oversized files are still truncated to 32 KiB on read (existing behavior) but are not auto-formatted.
- `is_structurally_sane()` is intentionally light (canonical anchor/free layout). It is not used to auto-format; it exists to make the identification/structure distinction explicit.
- `format_if_uninitialized()` was narrowed defensively (all-zero only); this is consistent with CR22-01 but is a public-semantics tightening (no in-tree callers before/after).
- BIOS boot smoke was not run here (no ROM/disc in worktree; supervisor gate). Targeted cargo tests pass and NVRAM fresh-image formatting cases remain green.
