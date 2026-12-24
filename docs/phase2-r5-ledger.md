# Phase 2 Round 5 — interrupt/FIQ investigation ledger

Runtime/model: `opencode-go/hy4-flash` (`PI_MODEL=hy4-flash`,
`PI_PROVIDER=opencode-go`, verified via env). Single dispatched Orca worker
(`task_834c4322d301`, `orca_session_id:056588da-5f55-456b-8f6b-7a3f2693ebc6`),
no subagents/helpers used.

- Worktree: `mao2009/r5-a-interrupt` at `8eaa1c3` (main/r26 integration lineage).
- Target: `mao2009/RePlay3DO` PR #19, `phase2/r3-supervisor`, baseline HEAD
  `ea0963726644bc8b8dc2788d10f729ad8f282ab8` (read-only via `git show`).
- Changed files: `docs/phase2-r5-operator-analysis.md`, `docs/phase2-r5-ledger.md`
  (documentation only; no product/test code changed, no commits/pushes).

## CR dispositions

| ID | Disposition | Summary |
|---|---|---|
| CR-R4-09 | **RESOLVED (analysis correction)** | `0x20000089` / `0x20000009` have **bit 29** (`INT_XBUS_DMA`, 461 requests, PC `0x2a730`), not bit 31. Bit 31 (`INT0_SECONDARY`, `0x80000000`) is a derived INT1 summary, not a raw source; true bit31 count in `5do-fiq400.txt` is 299 requests (301 lines), all `reason2=0x1`. FiveDo `reason1` = raw `_registers[0x40]` at FIQ request/entry (which includes the maintained bit31 summary), not a raise delta and not mask-gated; RePlay3DO's equivalent observation is `peek(REG_INT0_PENDING)` at `0x21ea8`, whereas the debugger `cause` is `peek_raw(0x40) | (peek_raw(0x60) << 8)`. |
| CR-R4-10 | **PARTIALLY_RESOLVED** | Recounted local traces and established a semantic kernel-PC mapping (mostly +8; DMA raise +4). FIQ onset differs (f=59/61 in 5DO vs f=209 here). At the corresponding handler INT0 read in f=210..219, 5DO enables bit11 AudioFIQ while ours does not. The instruction-level first causal divergence at the OpenFolio/PrivServer wakeup remains unproven; equal frame/cause values are not treated as invocation proof. |
| CR-R4-11 | **NO CODE FIX (evidence insufficient)** | No product-code change implemented. bit29/bit31 handling follows the reference; INT1/DMA8 and XBUS DMA are refuted as sole causes. Speculative fixes (forcing interrupts, unmasking bit3/bit11, injecting wakeup/spin-word writes, PC/error forcing) rejected. Follow-up: handler-trace experiment with paired cause bits at identical handler PCs; DSP clock/AudioFIQ hypothesis testing; timer-phase and FIQ-onset investigation. |

## Evidence / repro

All evidence is local numeric trace data (no BIOS/disc bytes transmitted):

* `/tmp/r3-artifacts/5do-fiq400.txt`, `/tmp/5do-fiq.txt`, `5do-clio220.txt`,
  `5do-kprint400.txt`, `5do-watch400.txt`, `5do400.json`, `5do930.json`,
  `5doclio.json`, `5dow.json`.
* `/tmp/r3-artifacts/int-850.jsonl`, `clio-int.jsonl`, `mmio400.jsonl`,
  `mmio400.json`, `dma850.jsonl`, `swi-1000.jsonl`, `spinflag.jsonl`,
  `chunk-writes.jsonl`, `baseline-1200.json`, `after-dma8-3000.json`.
* `/tmp/r4-artifacts/run812.json`, `r4-events.jsonl`.
* Local definition sources (read only, no code copied):
  `/tmp/5do-src/src/FiveDo.Clio/Clio.cs`, `FiveDo.Core/Models/InterruptTelemetry.cs`,
  `FiveDo.Cli/Program.cs`, `FiveDo.Dsp/Dsp.cs`, `FiveDo.Madam/Madam.cs`;
  `/tmp/opera11/libopera/opera_clio.c`, `opera_dsp.c`, `opera_madam.c`;
  baseline `ea09637` `crates/replay3do-clio/src/lib.rs`,
  `crates/replay3do-core/src/bus.rs`, `crates/replay3do-core/src/debugger.rs`.

## Test outputs (worktree HEAD `8eaa1c3`, no code changed)

* `cargo test -p replay3do-clio` → **31 passed, 0 failed** (0 doc-tests), incl.
  `xbus_dma_completion_uses_int0_bit_29`, `dsp_audio_request_raises_int0_bit_11_once`,
  `raising_the_int0_secondary_summary_bit_is_ignored`, `int1_sources_feed_the_fiq_line`.
* `cargo test -p replay3do-core --lib xbus_dma` → **10 passed, 0 failed**.

## R5 code integration (Supervisor-integrated worker changes)

The following worker changes were integrated into PR #19 after source inspection:

| CR | Disposition | Integrated outcome / remaining scope |
|---|---|---|
| CR-R4-01 | VERIFIED_NO_CHANGE_REQUIRED | Kept full requested DMA8 DEST/PROGRESS advancement, boundary-clamped RAM writes, 24-bit DEST wrap, negative-length behavior, and completion interrupt based on reference behavior and existing contract. Word-rounded non-multiple-of-four reference behavior remains unconfirmed. |
| CR-R4-02 | PARTIALLY_RESOLVED | Added connected joypad packet -> pbus FIFO -> DMA8 bytes, 0xFF chain/idle fill, reset/frame/input refresh, and restore reconstruction. Bus reset clears pressed state on both ports. Non-joypad devices and the semantic mapping of legacy START/P/X bits remain open; FIFO consumption for an out-of-RAM destination is modeled but not hardware-confirmed. |
| CR-R4-03 | VERIFIED_NO_CHANGE_REQUIRED | Kept synchronous completion; MCTL clears PLAYXEN and makes INT1/summary observable before the next CPU instruction, supported by reference call sequence and tests. |
| CR-R4-04 | PARTIALLY_RESOLVED | Explicitly kept all-zero v6 DMA8 triple -> idle sentinel for pre-DMA8 v6 compatibility. Real old-v6 contracts prove the payload cannot distinguish a later explicit 0/0/0 armed transfer; that residual ambiguity is documented. |
| CR-R4-05 | PARTIALLY_RESOLVED | Private neutral v6 fixtures generated with code from `8eaa1c3` and `8d69b78` were decoded by current code and checked for CPU/CLIO/MADAM/RAM/DMA8 restoration plus four-instruction continuation. They are selected synthetic states, not every historical guest state. |
| CR-R4-06 | PARTIALLY_RESOLVED | ARM60 empty LDM/STM semantics remain unconfirmed. In the 812-frame Operator trace no empty-list instruction or Undefined exception occurred, so this is not the observed boot path. |
| CR-R4-07 | FIXED | Added range-overlap direct-write observation for XBUS DMA and DMA8, and a coarse, explicitly labelled MADAM CEL bounding range; no per-byte logging. The CEL marker is not represented as an exact changed byte, and out-of-range CEL destinations no longer expand the bbox. |
| CR-R4-08 | FIXED | Word-write watch matching and old-value/event address now use the effective aligned address; requested/effective distinction is retained in a marker. |
| CR-R4-09 | PARTIALLY_RESOLVED | Corrected the bit29/bit31 error and reason definition; this is an analysis correction, not proof that either source caused the Operator stop. |
| CR-R4-10 | PARTIALLY_RESOLVED | First observational differences are recorded, but the first causal divergence remains UNKNOWN at instruction level. |
| CR-R4-11 | OPEN | No synchronized same-invocation FIQ comparison establishes the Operator root cause; a paired handler/timer/task/DSP trace remains follow-up. |

### Integrated verification and real-game run

At integrated source HEAD `3a618f82971858b93f5817f72a9ed44e70671fed`:

- `cargo fmt --all -- --check`: PASS.
- `cargo test --offline --workspace`: **579 passed, 0 failed** (per-crate result sum after reviewer follow-up fixes).
- `cargo clippy --offline --workspace --all-targets`: PASS; existing warnings remain, none introduced by changed code.
- `cargo build --offline --release -p replay3do-libretro`: PASS; `scripts/check-libretro-abi.sh`: 25/25 symbols.
- `cargo deny check licenses`: FAIL on the existing 12 first-party crates without approved license metadata. No license or deny exception was added.
- Same local BIOS and anonymized Disc 1, `replay3do run --frames 1000 --no-audio --json`: 1000 frames completed; CD commands 114, sectors 87, SWI 207, FIQ 1784, XBUS DMA 26, Undefined 0, final PC `0x284f4` in usr mode. Boot diagnostics still report `couldn't open 'Operamath' folio`; no title screen/gameplay/input playthrough was reached. This run is not a proof that the pbus change caused the higher counters; no same-condition old/new causal comparison has yet been completed.
- A second 1000-frame trace with `--write-trace 0x360cc`, `0x26bc0-0x26bcf`, and `0x36000-0x37000` retained two `direct_ram_write:xbus_dma` markers (`0x36500+0x800`, `0x364e0+0x800`) overlapping the broad task range. No retained marker overlapped the exact `0x360cc` spin word or `0x26bc0` item-table window. This is observation evidence, not a causal fix.

## Independent review (pin `d400fbb2c358bcee0045576cee96b3b38a9cf876`, base `ea0963726644bc8b8dc2788d10f729ad8f282ab8`)

The Beam Contributor review attempt failed with provider 429. Separate read-only Pi review at `d400fbb` (`opencode-go/hy4-flash`, `edit`/`write` tools excluded) returned **APPROVE_WITH_FOLLOWUPS**, zero blockers and five MINOR findings; all five were corrected or explicitly documented. Re-review at `8343e5a` by `opencode-go/glm-5.4` (edit/write excluded) returned **APPROVE_WITH_FOLLOWUPS**, zero blockers and five new MINOR findings (volatile FIFO reconstruction, out-of-range CEL bbox, private old-v6 fixtures, FIFO consumption past RAM, and port-1 reset state). Supervisor fixed the out-of-range bbox, documented/tested out-of-RAM FIFO consumption, and cleared both ports' pressed state on bus reset. The review pin `8343e5a` does not approve these newer fixes; a final re-review is required. Reviewers did not rerun full tests; supervisor reran gates after changes.

## Boundaries / blockers

* No commits, pushes, branch/worktree changes outside this worktree, or edits to
  other existing worktrees/files.
* No BIOS/ROM/disc bytes or comparison-emulator code were copied or transmitted;
  license boundaries preserved.
* Open (not a blocker for this bounded task): instruction-level root cause of the
  Operator OpenFolio/PrivServer wakeup failure remains unresolved; full DSP /
  AudioFIQ causal experiment needs a new instrumented run (not present in local
  traces).
