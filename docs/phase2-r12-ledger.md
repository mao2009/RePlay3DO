# Phase 2 Round 12 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: Lane A/B/D `opencode-go/hy4-flash`, Lane C + reviewer
`opencode-go/iceman-contributor-free` (Lane C failed/stalled, substituted;
reviewer `opencode-go/hy4-flash`). Billing: UNKNOWN (no metered data).

Base: PR #19 R11 end `0e46cc9`. Evaluator policy prepared+frozen in commit
`725b3c9` before the evaluated session: mission `replay3do-round12-operator`,
file sha256 `c073f673536dda36e8c6bedd670524eab1b08a202106b3b7654158673d2f677e`,
canonical digest `sha256:702f70930c98f15c64a37cdee944abe30d7a3c0a63f5f41290bf14a6f796106a`.
Gate base = `725b3c9`; full range from `0e46cc9` is CI/review scope.

## R11 experiment preservation (CR-R11-06)

Verified present at round start: `/tmp/r11-exp-sin` (arm.rs +112/-5),
`/tmp/r11-laneA-results.txt`. Preserved as branch `exp/r11-sin` (round-start preservation commit
`1fb88b9d2db2f6d1925322dd8ce201712ecfca46`; current branch head
`a6cf5742ee188ec5e2cdbeacdcd0bc9ab9082c5b` after Lane B timing tests/variants,
committed + pushed, NOT merged);
patch sha256 `67ff89920121699abd84dd624c60b67425c07dd8c2b7fb072e8edf29578794f9`,
results sha256 `ea7ad0ef393838a38edebfcfba412093ee5868f50adfc7a95ed81007b2534a29`.
Lane B built on this branch in the same worktree (uncommitted on top).

## Lane A (CR-R11-04/05/13/15): Operamath registration captured in ref

- Ref Operamath node: `0x1f11f0`, first present f95, written f91.
  Fields: +0 prev=`0x26818` (sentinel), +4 next=`0x1fbb90` (the "File" node —
  same address as ours' single node), +8 type=`0x104`, +0xc size=`0x100`,
  +0x10 name=`0x1f2211` (guest-BE "Operamath" stored in node), +0x14, +0x18=5, +0x1c=0x1a.
  List anchor `0x26800`, head `[0x2681c]`, sentinel `0x26818`.
- Registration writes (generic insert `0x1419c-0x141b4`, watch pc = insn+4):
  `[0x2681c]=0x1f11f0`, `[0x1f11f4]=0x1fbb90`, `[0x1f11f0]=0x26818`,
  `[0x1fbb90]=0x1f11f0` — i.e. Operamath node inserted BEFORE the File node.
  Context: cpsr svc, r0=list `0x26800`, r1=node, lr=`0x20760`; stack contains
  `0x41374` (module-side frames). Preceding init writes at `0x20638`,
  `0x20110..0x20144` (name/size fields).
- Caller chain: module startup in user mode at `0x41318`: `mov r0,#0x104;
  swi #0x10000` (RegisterFolio), dispatched `0x18468 → 0x1a760 → 0x19e78 →
  0x206xx → 0x2075c → 0x25be8 → 0x1419c`. kprint shows "Filesystem startup
  completed." f90 then `operamath ($040F00) ...` f91.
- Search success in ref: the walk continues past the first node and the
  folio registers at f91 (OBSERVED via writes above); the specific returning
  OpenFolio call pairing is INFERRED from the same-thunk callers (§12 R11).
- Ours (supervisor probes): module entry `0x42c30` (real base `0x40f00`) and
  RegisterFolio site `0x41318` NEVER execute by f400. Instead the staging
  entry `0x38230` (base `0x36500`, first sector only) IS reached at f214 in
  svc mode, and `0x36918` (SWI site in staging copy) never executes. At f214
  the final copy at `0x40f00` contains none of sectors 306–308 yet; by f400
  it is complete. So in ours the kernel executes the init entry PC `0x38230` from the staging
  base while the final copy is still incomplete (base-selection mechanism
  UNKNOWN: loader base computation vs load-completion signalling race not
  yet traced) — the module init therefore never registers the folio.
- CR-R11-15 PC discrepancy resolved: loop head `0x18fc0`, compare `0x18ff4
  TEQ r6,r5`, branch `0x18ff8`, SWI-relative offset 379 — R11 report cited
  the loop entry, ledger the compare; both correct, different instructions.
- CR-R11-05 (`0x268fc`): NOT RUN (target contents not compared).

First observed divergence (refined): kernel module-entry base selection —
ref executes Operamath init from complete image at `0x40f00` (entry
`0x42c30`) and registers via SWI 0x10000; ours executes entry from staging
base `0x36500` (entry `0x38230`) with only sector 306 present and never
registers. First causal divergence: NOT claimed (loader inputs not yet
traced: AIF header parse / load-complete signal).

## Lane B (CR-R11-01/02/03/06/12/18/19/20): timing refinement experiments

In exp worktree on branch `exp/r11-sin`:
- Timing unit tests added (57 cpu tests pass): ALU=1, reg-shift=2, LDR=6,
  STR=8, LDM n=3=8, STM n=3=10, B/SWI=6, MUL bounds, cond-fail=1, PC-write=6 (N=4 table).
- Variants at 400f (cycles/instr, SWI, PC): fetch-only 1.94 (42,918,728 instr),
  data-access-only 6.72, N=2 integrated 5.85 (14,241,932), N=4 integrated 8.82
  (9,447,342). SWI=158, CD=99, sectors=70, XBUS DMA=9 invariant across a 4.5x
  throughput range; final PC 0x284ec/0x284f4 (spin region).
- Responsibility separation: current experiment charges class cycles in CPU
  plus ROM-only fetch wait in bus terms; DRAM fetch counted once (base S).
  Double-counting avoided for DRAM; ROM wait accounting remains crude
  (+16/fetch) — reason for overshoot vs reference ~3.94.
- Judgment: closest single change to reference throughput is N=2, but
  average matching is not spec proof. H1 (timing causes stop) weakened
  further within tested variants; H6 (fetch-only nonconformity) stands as
  observation. No integration (Condition II not met: no datasheet-validated
  bus-wait model yet).

## Lane C (CR-R11-09/09A/09B/09C/11): ring invariants (supervisor substitute)

Worker stalled >30 min with no edits (output-limit loop); stopped and
substituted by Supervisor (recorded as delegation failure).
- Invariant analysis: `instruction_limit` changes only in
  `start_instruction_trace`, which also clears the ring and resets
  `instructions_evicted`; within a session the limit is constant, so
  `len == limit` guard is safe (len can never exceed limit; limit 0 disables).
  NO_CHANGE_REQUIRED for the guard.
- `InstructionRecord` has no sequence field (pc/cpsr/insn/registers only);
  oldest/newest index reporting skipped (would need a counter in the record
  path — deferred, noted).
- Test added: restart clears ring + resets evicted counter + new limit
  applies (extends `instruction_trace_respects_its_byte_budget`). 54 debugger
  tests pass.
- Perf spot check (218f, single run each): instructions off 5.39s, on 5.46s
  (~1% — noisy single measurement, NOT a benchmark claim). Guest registers
  identical on/off.

## Lane D (CR-R11-07/16/17): evaluator evidence design

Hy4 scout report (`/tmp/r12-wD/design.md`): no legitimate observed path for
test/runtime/review evidence exists without trust flags or an evaluator-side
adapter. Minimal design: new `ci.rs` engine adapter (`--ci-run/--ci-repo/
--ci-required-job`, authenticated fetch pinned to repo/workflow/HEAD,
fail-closed, produces `test_result`/`build_result` as engine-generated
observed evidence; OIDC attestation as phase 2). Owner decisions needed:
trust architecture, pins, credential handling, whether evaluator repo may be
modified in a future round. No evaluator changes made; no trust flags added.
Gate at final HEAD uses git adapter + CI analyzer-report (self_reported).

## CR-R11-08/10/14 operations

Model pre-check done (`pi --list-models`); fan-out override error from R11
was repeated once at launch (top-level model applied to all), detected via
fleet status within the first minute, corrected by relaunching single-task
calls with correct per-run models (Hy4 confirmed actual for A/B/D).
Token accounting: Lane B (folio) 118k tokens / 38 turns (R11 figure belonged
to the folio scout — the R11 report's attribution to Lane B timing was
wrong; corrected here: 118k was Lane B folio scout in R11). R12 token
figures: only fleet-displayed counters available (partial); unknown =
UNKNOWN. Lane C iceman stalled (output-limit loop) → substituted.

## Product changes

- `15364d7` (R11, carried): diagnostic byte-limit CLI.
- This round: `1813cd1` ring restart/eviction assertions (tests only).
- No HW/boot product change; S/I/N experiments remain isolated on branch
  `exp/r11-sin` (current head `a6cf574`, preserved, not merged).

## Quality gates

Workspace tests 591 PASS (unchanged count; assertions added inside existing
test), fmt PASS, clippy PASS (existing warnings), libretro release PASS,
ABI 25/25, licenses FAIL (pre-existing). 812f baseline unchanged.
Evaluator gate: see final report.

## Verdict

PARTIAL_CHECKPOINT: registration mechanism fully mapped on ref side and the
ours-side failure localized to module-entry base selection (staging vs
final) with truncated image; loader-input cause still UNKNOWN. Timing
variants narrow the model space (N=2 closest; fetch-only nonconformity
stands) without breaking the stop. Next: trace the loader's base computation
inputs (AIF parse at 0x23d5c/0x206xx and load-complete signal) on both sides.
