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
| CR-R4-10 | **RESOLVED (recount + divergence bounds)** | Recounted all local 5DO and RePlay3DO traces; kernel PCs compare at a constant +8 offset (DMA raise +4), so same-PC/same-frame comparison is valid. First observational divergence: FIQ onset f=59/61 (5DO) vs f=209 (ours); at the same handler INT0 read in f=210..219, 5DO's mask enables bit11 AudioFIQ from f=109 and 0x40 reads show bit11 15%, bit31 52%, bit29 32%, while ours never enables bit11 and shows bit11 0%, bit31 3.6%, bit29 1.8%, bit8 31.7%. INT1 dispatch path matches PC-for-PC (+8). First *causal* divergence at the frame-812 OpenFolio/PrivServer wakeup remains unproven at instruction level; AudioFIQ/DSP inactivity is the strongest concrete upstream divergence but is not causally linked to the stop. |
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

## Boundaries / blockers

* No commits, pushes, branch/worktree changes outside this worktree, or edits to
  other existing worktrees/files.
* No BIOS/ROM/disc bytes or comparison-emulator code were copied or transmitted;
  license boundaries preserved.
* Open (not a blocker for this bounded task): instruction-level root cause of the
  Operator OpenFolio/PrivServer wakeup failure remains unresolved; full DSP /
  AudioFIQ causal experiment needs a new instrumented run (not present in local
  traces).
