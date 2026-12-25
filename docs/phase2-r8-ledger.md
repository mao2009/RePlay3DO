# Phase 2 Round 8 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: `opencode-go/iceman-contributor-free` via Pi subagents (model confirmed
in `pi --list-models` and in each run's fleet status; OpenCode CLI not used).
Free-tier billing state could not be independently confirmed: UNKNOWN.

Base: PR #19 `phase2/r3-supervisor` R7 end `43aa765` (== remote at round start;
PR OPEN). Same local BIOS (oss-3do-bios, md5 `390f5e75…`) + Psychic Detective
Disc 1 as R6/R7, read-only; no BIOS/disc bytes copied into the repo or artifacts.

Note: the `toadfish` worktree directory was externally deleted mid-round and
recreated by the Supervisor at the same path/branch/HEAD (verified clean);
no commits were lost.

## Baseline reproduction (REPRODUCED)

812 frames bit-identical to R7: cycles 169,166,413; instructions 128,746,953;
SWI 158; FIQ 1,365; Undefined 0; CD commands 107; sectors 73; XBUS DMA 12;
final PC `0x284e8` usr. Still spinning at round end; no title/gameplay.

## Operator causal investigation (new evidence, event-aligned)

Method: paired write-traces / instruction traces / CLIO traces of ours vs
reference 5DO 1.27.0, same BIOS/disc, synchronized by kernel events (not frame
numbers). Evidence classes: OBSERVED unless stated.

1. Kernel flag words are pool/chunk bookkeeping, downstream of task creation:
   - `0x26ee0` = system item-table capacity, +0x80 per chunk, written at
     `0x19dd8` (ours) / `0x19ddc` (ref). Ours reaches `0x80` (chunk 0) once at
     f210; ref reaches `0x80` f66, then `0x100` f110, `0x180` f179, `0x200`
     f183, `0x280` f189, `0x300` f311.
   - `0x26ed0` = allocator bitmap word, written at `0x1ca48` (ours) /
     `0x1ca4c` (ref) with allocation-order register r0 = 2, 3, 5, 7 on both
     sides: `0x3fff -> 0x3ff8 -> 0x3ff0 -> 0x3fc0` (both), then ref-only
     `-> 0x3f00` (allocation #7 at ref f100). Ours stops after #5 (f212).
   So the flags are effects; the missing event is allocation/task #7 creation
   by the task created at #5. No product change is justified by the flags
   themselves.
2. FIQ timer callback (`0x1fd5c`) instruction path is identical in captured
   windows on both sides (ours f240 ring; ref f105 ring): queue-single-entry
   taken (`BEQ 0x1fdac`), switch flag `[r9+0xbb]` stays 0, timer calls
   `0x1c8ec`/`0x1c82c` execute, return restores the interrupted (spin) task.
   Ref captured callbacks also take the single-entry path, so the timer tick
   is evidently not the switch mechanism; switching occurs at SWI-return
   scheduling. First divergence is therefore bounded to SWI-return task
   selection after task #5 creation / the OpenFolio send (SWI `0x10024` at
   ours f215, cycle 44,843,349, PC `0x34580`), where ref subsequently runs
   the #5 task (creating #7) and ours returns to the Operator spin task
   (`0x284e8`); SWI activity in ours ceases after f220.
3. Ready/wait queue manipulation (`0x26840`/`0x26860`, PCs `0x14118`/`0x14140`/
   `0x141a0`) operates on the same task-context pointers on both sides
   (`0x1fede0`, `0x1ff840`, `0x1fd3c0`, …); ref performs far more
   insert/remove operations (506 vs ~7 in the retained windows).
4. CD timing (OBSERVED): first CD command ours cycle 6,378,349 (f30) vs ref
   1,821,728 (f8), same command sequence (`0x82,0x8b,0x8d,0x8c,0x10…`).
   Instruction throughput at f400: ours 42,917,273 vs ref 21,193,255 with
   equal cycles/frame (208,333 vs 208,546) — the CPU cycle models differ
   (ours costs fetch only: DRAM 1, ROM 17, data accesses free,
   `arm.rs:645`, `bus.rs:1011`). This explains the early lag but is NOT
   proven causal for the stop (kernel transition values are identical).
5. DSP (CR-R7-07): still `dsp_instructions=0`, zero guest accesses to the CLIO
   DSP window; the audio folio init never runs because its task is never
   created/scheduled (upstream of #7). DSP remains a downstream effect, not
   an independent missing clock (path verified in R7).

Root cause: NOT proven. First causal divergence: bounded to SWI-return
scheduling after task #5 creation (missing task #7 creation), i.e. narrower
than R7's bound but still requiring the scheduler-choice inputs at that SWI
return (next round: capture that return's context on both sides).

## CR-R7 dispositions

- CR-R7-01 FIXED (`c943f5b`): native v9 `pbus_fifo=None` rejected in decode;
  `Some(empty)` accepted; legacy v6/v7/v8 migrate with `None` and rebuild.
- CR-R7-02 FIXED: `PBUS_FIFO_MAX_BYTES=64` named emulator-internal defensive
  cap (not a hardware claim); decode peeks declared length before allocation;
  boundary tests 0/cap/cap+1.
- CR-R7-03 FIXED: non-0xFF remainder regression (2 ports, remainder
  `[0x88,0x80,0xFF,…]` preserved; next DMA8 delivers remainder then 0xFF fill).
- CR-R7-04 PARTIAL: DTO-coupling documented on `SaveStateV8`; no redesign
  (would delay boot work); synthetic v6/v7/v8 tests retained.
- CR-R7-05 IMPLEMENTED in this round's method: event-aligned comparisons
  (allocations, SWI, callback entries) with frames/cycles as auxiliary only.
- CR-R7-06 PARTIAL: callback instruction paths compared both sides (item 2
  above); CPSR/banked-register-level diff of the SWI-return choice remains.
- CR-R7-07 RESOLVED as downstream (item 5); no DSP forcing.
- CR-R7-08 PARTIAL: CD first-command lag and CPU cycle-model difference
  measured (item 4); no clock constants changed (no causal proof).
- CR-R7-09 RESOLVED as downstream bookkeeping (item 1): first missing write is
  allocation #7 (`0x26ed0 -> 0x3f00`, ref f100), not a flag-value bug.
- CR-R7-10 DONE: independent review at `357e417` (read-only, separate session):
  APPROVE_WITH_FOLLOWUPS, 0 MERGE_BLOCKER, 1 MINOR (R8-F1: missing
  migrated-then-reencoded round-trip test) — addressed by
  `migrated_legacy_state_reencodes_as_valid_native_v9`; final HEAD re-reviewed.
- CR-R7-11 OPEN (Owner): `cargo deny check licenses` still FAILs — all 12
  first-party crates lack license metadata; no metadata fabricated, no deny
  exceptions added. MIT adoption still needs Owner decision.
- CR-R7-12 PARTIAL: formal Evaluator path exists locally
  (`agent-evaluator` binary + this repo's policy, updated to the R8 mission);
  run with evidence-gated events at final HEAD (result recorded in PR/report).
  No PASS claimed for unrun rewards.
- CR-R7-13 IMPLEMENTED: reviewer receives literal diffs
  (`43aa765..HEAD`, base `8eaa1c3`) via git in the target worktree.
- CR-R7-14 IMPLEMENTED (record below).
- CR-R7-15 IMPLEMENTED: evidence classes used throughout (REPRODUCED /
  OBSERVED / HYPOTHESIS / UNKNOWN); no REFERENCE_EQUIVALENT or
  HARDWARE_CONFIRMED claims are made.

## Worker record (CR-R7-14)

All workers: specified `opencode-go/iceman-contributor-free`, confirmed actual
in fleet status, Pi route, cwd = this worktree.

| Worker | Scope | Outcome |
|---|---|---|
| W6 | CR-R7-01..04 implementation | SUCCESS: savestate.rs only, 34 savestate tests pass; committed by Supervisor as `c943f5b` |
| W1 | CR-R7-06 FIQ scout | FAILED: stalled, no artifact; Supervisor substituted (instruction traces above) |
| W2 | CR-R7-09 flag scout | FAILED first attempt (no output); retry produced trace files but wrong summary parse; Supervisor reran and produced transitions |
| W3 | CR-R7-08 CD scout | FAILED: degenerated/stalled, stopped; Supervisor ran CD experiment |
| W4/W5/W7 | timing/DSP/license scouts | Supervisor-executed (code reading + local runs) |
| W8 | Independent reviewer (CR-R7-10) | SUCCESS: APPROVE_WITH_FOLLOWUPS at `357e417`, 0 blockers (no-shell limitation recorded) |
| W8b | Narrow re-review attempt | Interrupted by Supervisor after W8 completed; not counted |
| W9 | R8-F1 round-trip test | SUCCESS: test added, 35 savestate tests pass |

Supervisor substitution is recorded, not hidden. No paid-model worker
substitution was used.

## Quality gates at ledger HEAD (local)

- Workspace tests: 590 passed (586 baseline + 4 new), 0 failed.
- `cargo fmt --all -- --check`: PASS.
- Clippy: PASS (pre-existing warnings only).
- Release libretro build: PASS; libretro ABI 25/25.
- `cargo deny check licenses`: FAIL (pre-existing, CR-R7-11).
- Real run 812 f: identical counters (above); after savestate fix the run is
  unchanged (fix touches save/restore only).

## Verdict

PARTIAL_CHECKPOINT: CR-R7-01..03 fixed with regression tests; Operator first
divergence narrowed to SWI-return scheduling after task #5 creation (missing
task #7), but root cause not proven and no boot fix claimed. Next priority:
capture both sides' context at that SWI return (ready-queue head, task bytes,
flag `[r9+0xbb]`) and find the first differing scheduler input.
