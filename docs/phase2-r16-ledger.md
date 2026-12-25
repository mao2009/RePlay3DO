# Phase 2 Round 16 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`opencode-go/muse-ember-1.1`, free quota).
Workers: Lane A/B/C/D/F/H `opencode-go/beam-contributor`, Lane A2/E/G
`opencode-go/iceman-contributor-free`; reviewer: see final report.
Billing/free-quota: all agents on opencode-go free models above; no paid
fallback, no 429 observed in any lane this round. GPT Luna NOT used;
Hy4 Flash NOT used. B3 remains DEFERRED_BY_OWNER.

Base: PR #19 `phase2/r3-supervisor` remote HEAD at session start
`c0c6f388ef8ae5b3db2c2ea3cbeb3588fe902bb5`. During the session a concurrent
session pushed docs-only commit `38f3278c066c284346bda1dcab8c87af7db0e8bb`
(validation-media anonymization completion, not authored by R16 agents);
this ledger is based on it. Working tree was clean at start and at ledger
write; no uncommitted changes were discarded.

## What Round 15 left open

Two unreconciled first-divergence claims in different alignments:
Lane A (poll loop `0x2acdc`: ours reads poll reg `0x03400540` as `0x01`,
extra iteration, idle spin) and Lane B (deferred-cleanup dispatch
`0x3d508`: ref Task-folio `0x3db3c` vs ours stream `0x393a8`).
Next step prescribed by R15: reconcile with a single aligned capture and
trace the item-list divergence upstream to its first differing input.

## Reconciliation (this round, supervisor-integrated)

Static kernel RAM (BE, base 0) resolves the mechanics:
`0x2acbc LDR r1,[r6,#0x140]` (r6=`0x03400400`, poll read), `0x2accc
TST r1,#0x70` (on fold `r5 & (r5<<4)`), `0x2acdc BNE 0x2acf0` exit,
fall-through increments device index `r0`. The R15 Lane A mechanics were
essentially correct (poll read PC is `0x2acbc`, not `0x2acdc`).

One aligned timeline in the SWI `0x10025` window (ref lines
967721..979765 vs ours 1278035+, Lane A2 + Lane D):
SWI entry at `0x3fa24` → identical `SendSignal(8)` queueing at `0x22af0`
(mask `0x100`, pending `0xc`) → **`0x3d508` dispatch divergence**
(ref `0x3db3c` Task vs ours `0x393a8` stream; 1415-instruction PC-identical
prefix from common anchor `0x3f970`, thunk-equivalent) → first poll-branch
divergence (inv[1] iter1: ref BNE taken slot0, ours reads `0x01`, BNE not
taken, exits iter2 slot1 with `0x31`) → ref receives signal `0x100` and
SWI returns 0; ours never does.

Verdict: the poll divergence is **downstream** of the dispatch
divergence (symptom of the already-diverged cleanup path), not its cause.
The earlier `0x3f878` SWI window is fully identical (4 poll invocations,
same outcomes), and no poll execution exists between SWI entry and the
dispatch divergence on either side. PC streams are identical up to
`0x3d508`; the list-content difference is identical-PC/different-data.

Process note (honest): R16 Lane A's first report claimed the opposite
mechanics (`0x2acdc` = LDR, no SWI `0x10025` in log). Supervisor spot-check
against static RAM words (`1a000003` BNE at `0x2acdc`, `ef010025` at
`0x3fa24`) and R15 traces refuted that report (wrong disassembly source /
log parsing); it was discarded and replaced by Lanes A2/C. Lane C's
initial "CONFIRMED POLL_DATA product defect" was likewise downgraded by
the A2 ordering evidence: ours did raise condition bits at slot1
(`0x31`→fold `0x10`, A2 inv[1] iter2); the slot0 `0x01` read
(Lane C file line 223170, `r0=0`) is post-dispatch behaviour, after
the `0x3d508` divergence, not an aligned HW-input difference.

## Causal chain now proven (ours empirical, Lane E/G/H)

1. Deferred-cleanup list (anchor `0x1fbc24`, sentinel `0x1fbc3c`):
   ours contains exactly **one** node — `0x1f1440` ("cd-rom") → item
   `0x1f12e0`, dispatch `[item+0x78]=0x393a8`. Ref cleanup dispatches
   Task (`0x3db3c`) **then** cd-rom (`0x393a8`), 2 passes.
2. Ours RAM at frame 230 contains **no Task item at all**: value
   `0x3db3c` occurs only at the static literal `0x3a7a4`; the cd-rom
   dispatch was copied to item `0x1f1358`. The Task node was never
   enqueued (single anchor insert traced: `0x141a0` from cd-rom init
   `0x3a938`, frame 219; item pointer set once at `0x3a70c`).
3. Refutes Lane F's interim hypothesis: the Task-vector call at
   `0x3a4c8` does **not** return 0 in ours — it is **never executed**
   (fresh full-boot harness, frames 0–260, 0 hits). Init fn `0x3a480`
   was entered exactly once (frame 219, `lr=0x3add4`) with type
   selector `r1=[r7,#6]=1` (cd-rom → `0x3a508`); the type-2 Task path
   (`0x3a490`) was never invoked. Cd-rom path alloc+vector verified
   working (`0x40480`→ID `0x4d`, `0x40430`→`0x19f90`→ptr `0x1f12e0`).
   Ref window shows the fn entered with `r1=2`, `0x3a4d0 BNE` taken
   (window-relative; ref102 starts mid-stream, its init exec at line
   1814991 belongs to the second load session — counts are not
   boot-complete on the ref side).
4. Therefore the earliest proven differing state is guest-internal:
   at frame 219 the device-descriptor enumeration surfaces only the
   cd-rom descriptor in ours; the Task descriptor is absent from the
   enumeration. Its producer is the boot-time device enumeration
   (caller region/function ~`0x3a194` dispatched via the indirect
   folio-vector call ending at `lr=0x3add4`), **not yet traced to a
   differing input**. No MMIO/CD/SWI/FIQ input to the termination
   condition was found this round; candidate upstream areas recorded
   in earlier rounds (boot-time CD-probe divergence at BIOS wait
   `0x3003664` noted in Round 19B documentation; item/free-list state
   at `0x37fb4`) remain **unproven** for this chain and were not
   re-litigated without new evidence.

## Hypotheses status

- H2 (SWI 0x10025 non-return mechanism): CONFIRMED precisely —
  loader TCB signal `0x100` never arrives because the deferred-cleanup
  list lacks the Task node whose delete path supplies it (R15 statement
  refined: not "server never readied" in general, but a missing list
  member originating at device enumeration).
- Poll-loop-as-cause: REFUTED (downstream symptom, see timeline).
- Lane C POLL_DATA product defect: REFUTED as stated (post-divergence).
- Free-list defect: still REFUTED as a direct defect (R14); as upstream
  enumeration input: UNKNOWN.
- DMA8/INT1 completion: REFUTED at tested scope (R15, unchanged).
- Boot device-enumeration divergence root: UNKNOWN (next target).

## Product changes

None. No `crates/` defect was causally proven this round: every
divergence traced to a guest-internal value (descriptor enumeration /
list membership) whose emulator-side producer was not isolated.
Per mission rules, no speculative fix was applied.

## Quality gates

No product code changed (ledger only). `git diff --check` clean in
working tree at ledger write; workspace build/tests NOT_RUN this round (docs-only change;
last verified state per R15 ledger: 591 PASS, 812f baseline exact —
not re-verified here, recorded honestly as NOT_RUN).

## Verdict

PARTIAL_CHECKPOINT (condition D): the two R15 first-divergence claims
are reconciled on one aligned timeline; the blocking chain is proven
down to a precise guest state — device enumeration at frame 219 lacks
the Task descriptor, so the Task item is never created/enqueued, the
cleanup dispatch diverges at `0x3d508`, signal `0x100` never arrives,
and SWI `0x10025` never returns. Boot stage reached remains S5
(Operator execution / module-load request); S6 not reached. The
remaining gap (no GPR-annotated 5DO reference trace for the boot
enumeration window) is an evidence limitation, not an external
blocker, which is why condition D is more apt than C.
Next: trace the boot-time device enumeration (~`0x3a194` caller of
`0x3a480`) from boot in ours vs ref, to the first differing descriptor
byte/list link, and check whether any emulator-visible input (CD probe
status at boot, item allocation state) determines it.
