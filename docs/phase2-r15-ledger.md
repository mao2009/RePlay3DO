# Phase 2 Round 15 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: Lane A/B/C `opencode-go/hy4-flash`, Lane D
`opencode-go/iceman-contributor-free`, reviewer `opencode-go/hy4-flash`.
Billing UNKNOWN. GPT Luna NOT used this round (O-15-02); advisor attempt in
R14 failed (403) and is not retried. Evaluator policy frozen (round12);
improvement DEFERRED_BY_OWNER.

Base: PR #19 R14 end `4a77dbd` (local == remote at start).

## Lane A: event #50 reverse trace (CR-R13-01 successor)

- Event #50 (`0x14188 STR r1,[r2]`) is free-list unlink `0x14178` via
  trampoline `0x25bb8`; `lr=0x1d4cc` identifies call site `0x1d4c8 BL 0x25bb8`
  inside allocator `0x1d0ac`. Caller chain in ref:
  `0x60460 → 0x62258 → 0x1d5a4 → 0x1d640 BL 0x1d0ac → 0x1d2cc/0x1d37c →
  0x1d4c8 → 0x14188` (unlinks block `0x364d0`, size 0x20, flags 0x1d).
- Event #50 is NOT the blocked SWI itself: it is the next allocation AFTER
  SWI 0x10025 at `0x3fa24` returns in ref (return at ref offset 73,740, then
  SWI 0x10003, SWI 0x30001, allocator pairs, then `0x1d5a4`).
- Ours executes the same SWI 0x10025 at `0x3fa24` (cyc 45,998,890) but never
  returns. PC-for-PC match with ref holds for 3,746 instructions; first
  divergence claimed at FIQ CD/XBUS poll loop `0x2acdc BNE`: ours reads poll
  reg `0x3400540` as `0x01` (TST #0x70 false, extra iteration), ref takes
  branch; then `0x2adf4 BEQ` with `[r4+0x2c]=0` in ours → idle spin.
  NOTE: Lane B's aligned comparison found a different first divergence
  (0x3d508 dispatch, §Lane B) in a different SWI instance window; the two
  claims are at different aligned pairs and are NOT yet reconciled.
- AIF header fields identical both sides; only relocation prologue words
  differ (ours raw staging bytes vs ref patched).

## Lane B (CR-R13-02 successor): SWI 0x10025 wait object identified

- SWI 0x10025 = DoIO. Request block at r1=`0x37e90` (buffer `0x41700`,
  len `0x1800`, IOReq item `0x1f1b80`, owner `0x30053`).
- Wait object: TCB signal pair of loader task `0x1ff840`
  (pending `[TCB+0x30]=0x1ff870`, wait mask `[TCB+0x34]=0x1ff874`),
  managed by `0x22c90` AddWaitSignal / `0x22ab0` SendSignal.
  Awaited completion signal bit = `0x100`.
- Ours: first SWI (0x3f878) returns (mask 0x108, wake). Last SWI (0x3fa24):
  SendSignal(0x8) finds mask `0x100` → queues pending `0xc`, mask stays
  `0x100` forever; scheduler falls to Operator idle `0x284e8`.
  `SendSignal(0x108)` fires 92 times but always to task `0x1fd3c0`, never
  to loader TCB `0x1ff840`.
- Ref: same SWI returns 0 after ~12k instructions; satisfying event is the
  deferred-cleanup chain signalling bit 0x100. Lane B's claimed first
  divergence: `0x3d508 LDR pc,[r8,#0x78]` — ref dispatches `0x3db3c`
  (Task-folio delete) while ours dispatches `0x393a8` (cd-rom item delete)
  because the deferred-deletion list contains different items.
- No emulator bus/CLIO/CPU status defect proven by Lane B; the guest-side
  item-list divergence is the first concrete state difference, its HW
  cause unisolated.

## Lane C (CR-R14-01..04): DMA8/INT1 completion path exonerated at tested scope

- Order ours: PLAYXEN write → synchronous transfer + DEST/PROGRESS/LEN
  update → PLAYXEN clear → INT1_DMA8 raise → INT0 bit31 summary → FIQ →
  guest handler reads `0x60/0x68`, clears `0x64`. All 18 DMA8 completions
  match ref102 PC-for-PC and CPSR-for-CPSR. XBUS DMA FIQ at f221 matches ref.
- Negative-length path exists in ours (raises INT1 without transfer) but is
  DORMANT: all 18/48 len writes are `0xc4`; guest never reads DMA8 regs.
  Hardware equivalence of the dormant path remains unverified; existing
  tests assert our contract, not datasheet (CR-R14-06 noted, no change).
- INT1 handler (`0x33358`) only increments counters in ref too; it does not
  signal the loader server task in either. No completion-path defect found.

## Lane D (CR-R14-05/06)

- DirectWrite/step-event limits: trace JSON reports emitted/dropped/
  retained; step_events are drained per instruction with limit 4096
  (`machine.rs:227`); no evidence of relevant loss in the f220 windows
  (events_dropped=0 in the 218f runs). Named DMA8 tests exist and assert
  the current synchronous contract (bus.rs tests).
- Baseline 812f re-verified EXACT (cycles/instr/SWI/FIQ/PC all match).

## Hypotheses status

- H1 (timing causes stop): no new support; deferred by owner priority.
- H2 (registration absence): mechanism now precise — SWI 0x10025 never
  returns because loader TCB signal 0x100 never arrives; deferred-cleanup
  dispatch diverges upstream (`0x3d508` item selection). Root HW cause
  still UNKNOWN.
- H4 (DMA8/INT1 completion path): REFUTED at descriptor+DONE/FIQ scope (Lane C).
- Free-list defect: REFUTED (R14). Poll-reg claim (Lane A 0x2acdc):
  UNRECONCILED with Lane B's 0x3d508 claim (different aligned pairs);
  both are guest-internal divergences whose emulator-side cause is unproven.

## Product changes

None. No causally-proven emulator defect was found; guest-internal
divergences (item-list order, poll-loop branch) have no proven HW input
difference (payloads exact, DMA/INT1 identical, allocator identical prefix).

## Quality gates

Workspace tests 591 PASS (unchanged), fmt PASS, 812f baseline EXACT.
Evaluator gate at final HEAD: see report.

## Verdict

PARTIAL_CHECKPOINT: wait object and blocking branch precisely identified
(TCB signal 0x100 on loader task 0x1ff840; SWI 0x10025 non-return), and the
deferred-cleanup dispatch divergence (`0x3d508`) is the earliest concrete
guest-state difference in Lane B's alignment — but its emulator-side cause
is UNKNOWN and unreconciled with Lane A's poll-loop claim. Next: reconcile
the two alignments with a single register-bearing paired capture from SWI
0x10025 entry, then trace the item-list divergence at `0x3d4a0` upstream to
its first differing input.
