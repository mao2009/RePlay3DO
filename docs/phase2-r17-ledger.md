# Phase 2 Round 17 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`opencode-go/muse-ember-1.1`).
Workers: `opencode-go/beam-contributor` / `opencode-go/iceman-contributor-free`
(max parallel 2, explicit IDs, no paid fallback for workers, 0 observed 429).
Special Advisor (Round 17 only): `openai/gpt-6-luna` read-only, 1 initial
consultation (`/tmp/r17-advisor/ADVICE.md`, outside repo), no implementation,
no commits. B3 remains DEFERRED_BY_OWNER.

Base: PR #19 `phase2/r3-supervisor` = R16 end
`52cce269cdd493b6cc2cd1021782c6a1f270fd9a` (local == remote at start).
PR #19 vs `main` (`e8301671ed4f2ba6600f2410e117a2975a9b41cb`): CONFLICTING,
7 files, all docs/scripts (README, KNOWN_ISSUES, docs/*, retroarch-run.sh);
zero `crates/` product-code conflicts. Docs-only conflict resolution is a
follow-up; it does not affect boot work. MERGE_BLOCKED maintained.

## Advisor adoption (supervisor-recorded)

Adopted as hypotheses (tested below): (1) enumerator loop/dispatch state is
the top candidate — confirmed as the locus (walker -> gate -> init guards);
(2) boot CD-probe status as strongest named HW-facing lead — NOT tested this
round (no first-differing-value link established; recorded as next step).
Not adopted: forcing termination values before identifying the exact
instruction (advisor itself warned against it); Lane D intervention design
followed the advisor's "intervene only at exact decision point" constraint.
Advisor claim "ref traversal resembles inv8/type1" (echoed by Lane E/F
inference) was NOT adopted: Lane G direct PC evidence (teq#1 not-equal,
teq#2 equal at lines 1814991-1814995) shows the ref window traversal is
type-2. Advisor proposals treated as hypotheses throughout, per mission.

## Localization advanced this round

Round 16 chain refined (ours, insn230full + fresh harnesses):

1. Walker (SWI 0x30004 dispatch at `0x18524`, `lr=0x18528`, loop
   `0x3d82c..0x3d850`) iterates device/folio groups by id+index and calls
   gate `0x3ad10` via vtable `[0x1fbb90+0x13*4]`. Gate passes for all 29
   invocations (groups: 0x20/idx0-7, 0x2c/idx0, 0x25/idx0-1,
   0x27/idx0-14, 0x37/idx0, 0x34/idx0-1) and tail-calls init fn `0x3a194`.
2. `0x3a480` is fallthrough inside `0x3a194` (not a call; `lr=0x3add4` is a
   literal-pool template pointer loaded at `0x3a478`). Four guards inside
   `0x3a194` gate descriptor dispatch `0x3a474`:
   A0 `0x3a278` blt on `0x404a8` return <0 (1 exit);
   A2 `0x3a294` beq on result `[sp,#0x5c]` bit31 clear (20 exits);
   A1 `0x3a2a8` bls on `[sp,#0x54] <= 0xe1` (4 exits);
   B `0x3a3fc` beq on `[sp,#0x3c]==0` (3 exits). Only inv8 (device 0x2c,
   idx0) passes all → descriptor type `[r7,#6]=1`.
3. B-guard feeder is a poll loop (`0x3a318..0x3a3e8`, max 8 iterations):
   each iteration calls `0x404a8` (thunk `mvn r12,#-34; b 0x381a4`
   dispatcher → kernel target `0x1bce8` → `0x1bafc`, DoIO-style identify)
   with device context r5; validity requires descriptor magic
   (`[r7+0]==1`, `[r7+1..5]==0x5a`, `[r7+6] ∈ {1,2}`, `[r7+0x60] <= 7`).
   First success-vs-B-exit branch is `0x3a38c bne` (magic prefix).
4. Ref successful traversal (ref102 line 1811358..1823698, type-2) passes
   all four guards identically to ours inv8; ref Task dispatch also occurs
   28x before the first SWI window, i.e. a Task node existed from before
   the (mid-stream) ref trace start. Fresh full-boot ref capture was not
   obtained (FiveDo ring cap ~200k instr observed; see Lane A report).

## Causal intervention experiment C1 (diagnostic, Lane D)

Single variable, /tmp-only harness (copy of R16 LaneG harness), pinned
BIOS (md5 `390f5e75…`), MEDIA-A-D1, `--no-audio`-equivalent. Control =
identical config, no poke (perf counts exactly match R16 pinned session).
Intervention: at PC `0x3a3ec`, first device-0x20 B-exit hit, poke
`[sp,#0x3c]: 0 -> 1` (one memory write; no PC/register forcing).

Result: forced invocation reached `0x3a474` with descriptor type byte
`0x00` (descriptor all-zero) → fell through to `0x3a6bc` convergence; no
type-2 entry, no Task dispatch, no SWI return (S6 not reached). Side
effect: walker stopped after 9 gates (vs 29 control), downstream counts
diverged. Verdict: B-guard is a necessary gate for `0x3a474` on that
invocation but NOT sufficient for Task progression — the guard protects
against dispatching an unready/zeroed descriptor. C1 falsifies
"B-guard bypass ⇒ Task/S6". Intervention existed only in /tmp harness;
repo tree clean; no product contamination.

C2 (diagnostic descriptor complement) was NOT executed: the type-2 device
group in ours is unidentified, and ref-side descriptor structure for it is
unobserved (no GPRs); complementing magic+type bytes without the remaining
fields would create inconsistent guest state (mission forbids) and, per
C1's walker-corruption side effect, would not isolate causation cleanly.
C3 (upstream input intervention) awaits Lane F successor: live capture of
`0x1bce8`/`0x1bafc` device-context fields per group with gate-reaching
media in the harness (Lane F could not run its fresh dump; supervisor
extracted target `0x1bce8` from insn230full PC stream directly).

## Hypotheses status

- Enumerator/guard locus (walker→gate→4 guards→poll-loop magic): CONFIRMED.
- B-guard as root cause / sufficient intervention: REFUTED (C1).
- Task device group identity in ours: UNKNOWN (no group reaches type
  dispatch except 0x2c/type1; Task may be registered in a different
  session/mechanism — ref type-2 traversal is post-second-SWI in window,
  while Task dispatch predates first SWI from before trace start).
- Boot CD-probe status (`0x3003664`) as enumeration input: UNKNOWN
  (advisor candidate 2; no link measured this round).
- `0x404a8` target reads/writes: PARTIAL — target `0x1bce8`→`0x1bafc`
  identified from PC stream; per-group context field dumps incomplete
  (Lane F fresh-run failure; supervisor-verified PC stream only).

## Product changes

None. No `crates/` defect causally proven; all discriminating values so
far are guest-internal (device context/result block/descriptor). No
speculative fix applied.

## Quality gates

Docs-only change. `git diff --check` clean (working tree). Build/tests
NOT_RUN this round (no product code change; R15's 591 PASS not reused as
current evidence).

## Verdict

PARTIAL_CHECKPOINT (condition D), with causal-intervention evidence:
the blocking locus is narrowed to device-identify (`0x404a8`→`0x1bce8`)
results per walker group — only device 0x2c ever produces a valid
descriptor in ours, so no type-2 descriptor exists to dispatch.
Next: live per-group dump of `0x1bafc` inputs/results (r5 context fields,
result block, descriptor writes) with gate-reaching pinned media in the
harness; identify which group is the Task candidate in ref (device id
from ref traversal context) and why its identify never fills the
descriptor; only then design C2/C3 or a product fix.
Boot stage remains S5; S6 not reached in any intervention.
