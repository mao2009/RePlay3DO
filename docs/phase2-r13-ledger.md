# Phase 2 Round 13 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: Lane A/B/C `opencode-go/hy4-flash`, Lane D
`opencode-go/iceman-contributor-free`; independent reviewer
`opencode-go/hy4-flash`.
Billing UNKNOWN. Evaluator/Enforcer improvement DEFERRED_BY_OWNER (O-13-02/03);
existing gate run at end, policy-integra frozen (round12 mission).

Base: PR #19 R12 end `f2beebe` (local == remote at start).

## Premise corrections (important)

Two R12 premises were wrong and are corrected by this round's evidence:
1. `0x38230` is NOT the Operamath AIF entry in ours. Break-pc hit at f214 is
   the kernel bit-scan routine (`ADC r3,r3,r3`, entered from `0x3a2d0`,
   lr=`0x3a2d4`, svc) reached after a task-switch restore at `0x1bd18`.
   The numerical coincidence `0x36500+0x1d30` misled R12's interpretation.
2. Ours does NOT dispatch the entry after only sector 306. The `0x38230`
   hit (f214, cycle 44,733,183) precedes ALL Operamath sector DMAs
   (f220–221). No `pc=0x36500/0x40f00/0x42c30` occurs in ours traces.

## Lane A (CR-R12-01/02): loader base selection

- Loader sketch (ours, from disasm): AIF tags parsed by
  `0x2046c -> 0x23f24 -> 0x23d5c` (tag dispatch types 0,1,2,3,4,6,0xfe,0xff
  writing fields at [r5+0xa/0x14/0x15/0x17]); module start `0x20600 BL 0x1d5a4`
  (alloc), `0x20630-0x20644` copies 10 header words, `0x2075c BL 0x20104`,
  `0x20760 LDR pc,[sp,#0xc]` (observed target `0x38708` = "File" folio in
  staging base `0x36500`).
- Base selection: `0x1d120..0x1d4e4 -> 0x1ce18`: `0x1d2cc LDR r7,[r0,#0x14]`
  walks memory list anchored `0x37fa0`; `0x1d350 ADD r1,r7,r5; STR r1,[sp]`
  computes align_up(item, alignment); allocation via SWI 0x10007/0x10006.
- First differing input: the allocator free-list itself. Anchor `0x37fb4`:
  ref first item `0x36520`/size `0x630` → `0x371b0/0x5c0` → `0x5c430`;
  ours `0x364d0`/size `0x20` → `0x36d00/0xa70` → `0x43b20/0x44e0` → `0x37fb8`.
  `[0x364f0]`: ref `0x40f00`, ours `0x40ef0` at f214 (0 by f400).
  AIF header fields themselves are identical (both bases, ours BE vs ref LE).
- Only relocation-prologue words differ (+0x00/+0x04/+0x10/+0x28): ours raw
  staging bytes vs ref patched (`e1a00000` NOPs, `0x40f00`).
- Hypothesis (INFERRED, not proven): base comes from the allocator's first
  suitable free item; differing heap layout (free-list chain) sends ours to
  staging while ref has the relocated complete image. Causal proof needs a
  register-bearing ref trace at `0x1d2cc/0x1d350/0x1ce18` (ref102 has none).

## Lane B (CR-R12-03): CD/DMA/RAM comparison

- CD commands, LBAs, DMA destinations and sizes for LBA306–309 are IDENTICAL
  ours vs ref at descriptor level (306→0x36500 len 0x800/0x7fc quirk,
  307→0x41700, 308→0x41f00, 309→0x42700; same packet bytes and observed
  leading words; full-sector payload identity for 306–309 is unverified).
  Control LBA303 matches 512/512 words.
- Order differs: ref stages all four at f89, then builds relocated image at
  `0x40f00`; the directly observed registration site is `0x41318` (SWI
  0x10000, f91), while entry-at-`0x42c30` (base+0x1d30) is an inference
  from the AIF offset, not directly observed in ref traces this round. Ours
  reads them f220–221, CPU-copies sector 306 verbatim (unpatched) to
  `0x40f00` (loop at `0x14898`, f220), never executes `0x42c30` by f230.
- Final-base content: ours vs ref diverges at +0x00/+0x04/+0x10/+0x28 (patch
  words) and from +0x100 onward ours matches ref in 0/64 words (sector 306
  region) — ours never performs ref's relocation/fixup pass into `0x40f00`.
  First words of all four DMAs match ref observations.
- First differing transfer-related event: NOT the CD/DMA itself (identical);
  divergence is downstream in loader execution order/completion handling.

## Lane C (CR-R12-01 support): entry creation path

- Ours init-task creation: f214 SWI 0x1002a at pc `0x40088`
  (args 0x38080 stack, 0x3fdd0, 0x40518), traced handler
  `0x18468 → 0x1fe3c → 0x2388c → 0x19c9c/0x232xx/0x23790/0x237ac`
  (stack base 0x38000, size 0x80, priority 0x13). Loader-init neighbourhood
  PCs `0x20634` (f214) and `0x20104` (f210) ARE reached but initialize the
  "File"/"kernel" nodes, never Operamath (`0x1f11f0` in ref).
- After creation, ours never reaches the Operamath RegisterFolio dispatch
  (`0x20104`→insert for Operamath node): the loader/init task either is
  never scheduled to completion or returns before relocation+dispatch.
  Which of these, and its HW precondition, is UNKNOWN.

## Lane D: baseline/preservation re-verification

- Ran 600f (not 812f — worker omitted --frames; values proportional, SWI/PC
  match baseline). exp branch remote tip `a6cf574…` confirmed; patch sha256
  `67ff8992…` matches record. CPU tests 33 pass (main worktree).
  Supervisor re-verified 812f baseline separately (identical counters).

## CR-R12-04 (`0x268fc`)

NOT RUN (target contents not compared). No evidence it drives loader path.

## CR-R12-05 preservation

R11 experiment preserved on `exp/r11-sin` (see §R11). R13 products:
this ledger + no product code changes. Worker artifacts under /tmp/r13-*/.

## CR-R12-06 timing

Deferred per brief (P2): no new timing experiments this round; exp branch
retained unmerged.

## Workers / operations

Launch model verification caught one fan-out override (Lane A first launch
failed on nonexistent cwd; relaunched correctly). Hy4 actual models
confirmed via fleet for A/B/C + reviewer. Lane D (iceman) bounded tasks
completed with the frame-count error noted above. Supervisor substitution:
only the R12-style loader probes (break-pc checks) were supervisor-run;
Lane A/B/C findings are worker-produced. Token figures: Lane B folio
(R12) 118k/38 turns carried as corrected attribution; R13 per-worker token
counts largely UNKNOWN (fleet counters partial).

## Product changes / gates

None (no product code modified). Tests 591 PASS unchanged, fmt PASS,
licenses FAIL unchanged, 812f baseline identical. Evaluator gate (existing
policy, frozen) run at final HEAD: see report.

## Verdict

PARTIAL_CHECKPOINT: CD/DMA descriptors exonerated for this load (identical descriptors and
observed leading words; full payloads unverified); failure localized to guest loader execution — free-list/heap
layout already diverges at allocation time, and ours never performs the
relocation+entry dispatch sequence. First causal divergence still NOT
claimed (loader inputs on ref side lack register capture). Next: paired
register-bearing capture at `0x1d2cc/0x1d350/0x1ce18` (ours vs ref via
stop-pc headers at successive loader PCs) to find the first differing
allocator input, and trace the f214-created loader task's execution after
f220 DMAs in ours.
