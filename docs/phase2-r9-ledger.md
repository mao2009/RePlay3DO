# Phase 2 Round 9 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: `opencode-go/iceman-contributor-free` via Pi subagents (confirmed in
fleet status). Free-tier billing: UNKNOWN.

Base: PR #19 `phase2/r3-supervisor` R8 end `5020382` (local == remote at start).
Same local BIOS (md5 `390f5e75…`) + Psychic Detective Disc 1, read-only.

## Evaluator policy freeze (CR-R8-03)

The R8 evaluation policy was NOT modified in Round 9 (the evaluated session
had already started when the R9 brief arrived; per §3 it must not be rewritten
mid-session). Frozen values at round start and end (identical, verified):
file sha256 `c956529aa314cdc3577c262f5eb392891f455930e349f67d84b210a3967bba04`,
canonical digest `sha256:761a9ba603c22cd6f79d41885b9750b5975eac98f4adb0cfe665d2ff25ec1d94`
(mission id still says round8 — cosmetic; the gate is run with base `5020382`).
Formal gate result: see PR/report (recorded after the run, §Quality).

## Baseline reproduction (REPRODUCED, unchanged)

812 frames bit-identical to R7/R8: cycles 169,166,413; instructions
128,746,953; SWI 158; FIQ 1,365; CD 107; XBUS DMA 12; PC `0x284e8` usr.

## CR-R8-01 SWI-return / folio-list investigation

Evidence classes below are per CR-R8-08 (OBSERVED / INFERRED / HYPOTHESIS /
REFUTED / UNKNOWN). "First causal divergence" is NOT claimed.

1. OBSERVED (alignment caveat): inside the OpenFolio (SWI `0x10024`) handler,
   both implementations execute the identical instruction prefix for 379
   instructions (kernel PCs `0x18468…0x18ff8`, compared instruction-by-
   instruction from our trace `/tmp/r9-wA/ours218.txt` and ref
   `/tmp/r9-wB/ref102.txt`; the SWI call sites differ — ours `0x34580`, ref
   `0x59838` — different module load addresses, so ordinal alignment by folio
   name is NOT yet proven). First difference at SWI-relative offset 379:
   `0x18ff4 TEQ r6,r5` / `0x18ff8 BNE 0x18fc0`. The routine at `0x18fc0`
   walks a singly linked list (anchor `0x26818`, node+0x10 compared
   pointer-wise then by case-insensitive `strcmp` at `0x25db8`, node+0 next,
   r6 = anchor sentinel): ours takes the exit (next == anchor after one
   node `0x1fbb90`, return 0 = not found); ref loops to further nodes.
2. OBSERVED: ours inserts exactly one node into that list (anchor `0x26818`)
   up to f260 — node `0x1fbb90`, linked at f214 by PC `0x141ac`
   (`[node]=0x26818`), fields set at f210/f214 (PCs `0x18a80`, `0x20634`,
   `0x2010c…`, `[node+4]=0x26e30` at `0x141a4`). Ref anchor traced identically
   zeroed; ref node addresses not captured (next step).
3. OBSERVED: ready/wait queue region `0x26800..0x269ff` at the event-aligned
   post-allocation-#5 instant (ours f213 vs ref f74) is word-identical except
   one saved-context pointer (`0x268fc`: ours `0x1fea30`, ref `0x1fe930`).
4. OBSERVED: ref ready-head rotation introduces new task contexts absent in
   ours — `0x1f2110` first at ref f81 (stack shows "…Operator" string,
   lr `0x185e4`), then `0x1f1260` (f89), `0x1edca0` (f108). Ours queue writes
   cease entirely after f220 (cycle 46,003,852) although timer FIQs continue.
5. OBSERVED: queue-entry stubs `0x20b10..0x20b60` never execute in ours by
   f300 (`--break-pc` probes, all complete 300 frames at spin PC); the
   scheduler helper `0x20bec` does execute in ours (hit at f215), as in ref.
6. REFUTED (simple form): "CPU cycle-model difference directly changes
   scheduler-visible state at the post-#5 instant" — item 3 shows identical
   queue memory at that instant despite the 2x throughput difference.
   A delayed-effect form (event ordering after f220) remains HYPOTHESIS.
7. INFERRED: the missing folio-list entry is the downstream effect of the
   folio's init/registration not completing in ours; which hardware event
   (message/DMA/timer) its registration waits on is UNKNOWN.

Root cause: NOT proven. First causal divergence: NOT claimed (no causal
proof). First observed divergence: item 1 (with alignment caveat) and item 4.

## CR-R8-02 CPU cycle model

Measured difference stands (R8: 42,917,273 vs 21,193,255 instructions at f400,
equal cycles/frame). Causal path to the scheduler input is REFUTED in its
simple form by item 3 above; no clock/factor changes were made.

## CR-R8-07 DSP

Unchanged: `dsp_instructions=0`, no DSP-window accesses; audio init task is
upstream of the same missing registration/scheduling. Independent DSP defect:
UNKNOWN (not proven either way); no DSP changes prioritized.

## CR-R8-04 licenses (Lane E)

Repository has no finalized license: `LICENSE-NOTES.md` states adoption is an
Owner decision (`BLOCKED_LICENSE`), audit recommends MIT as direction only.
No metadata was added (that would fabricate adoption). `cargo deny check
licenses` still FAILs on the 12 first-party crates. Owner decision items are
listed in the final report.

## CR-R8-06 DTO debt

Backlog only; no refactoring undertaken (no evidence it blocks boot work).

## CR-R8-08 evidence classification

Applied throughout this ledger. In particular "first causal divergence" is
not used; items are OBSERVED/INFERRED/HYPOTHESIS/REFUTED/UNKNOWN.

## Worker record

| Worker | Scope | Outcome |
|---|---|---|
| Lane A | ours SWI-return extraction (fresh 218f trace + parse) | SUCCESS: OpenFolio entry context + 379-instruction identical prefix located; allocation STR not in retained ring (recorded) |
| Lane B | ref SWI-return extraction (fresh 102f trace + parse) | PARTIAL: captured first OpenFolio context; allocator encoding search missed (different anchor used); Supervisor completed the offset-379 diff |
| Supervisor | queue dumps, list traces, break-pc probes, cycle-model analysis, license survey | Completed (recorded as supervisor work, not worker success) |

## Product changes

None in Round 9. No causal proof meeting §9 conditions was obtained, so no
hardware change was made (no clock adjustments, no forced scheduling).

## Quality gates (local, at ledger HEAD)

- Product code unchanged from `5020382`; workspace tests 590 PASS (R8 count
  preserved), fmt PASS, clippy PASS (existing warnings), libretro release
  PASS, ABI 25/25, `git diff --check` PASS (no diff at run time).
- `cargo deny check licenses`: FAIL (pre-existing, Owner decision).
- Real run 812f: identical counters (above). Evaluator gate: see final report.

## Verdict

PARTIAL_CHECKPOINT: first observed divergence narrowed to the OpenFolio
folio-list walk (list length) with identical queue state at the aligned
instant; root cause still UNKNOWN. Next: align OpenFolio calls by folio name
(read the compared string bytes at `0x18fc0` on both sides), then trace the
registration write that inserts the second list node in ref and its
precondition event.
