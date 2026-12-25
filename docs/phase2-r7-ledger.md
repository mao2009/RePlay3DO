# Phase 2 Round 7 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: Iceman Contributor Free via Pi (`opencode-go/iceman-contributor-free`,
confirmed in `pi --list-models`; OpenCode CLI is not on PATH on this host, so the
Pi route was used). Worker outcomes this round: W4 and W5 (scout) completed;
W2/W1 (scout) completed only after narrowing to single-range reads; W3 scout
did not produce a usable report (recorded as failed/incomplete, not counted);
the W5 implementation worker stalled without edits and was stopped — the
CR-R6-01 fix below was implemented by the Supervisor (delegation failure is
recorded, not hidden). No paid-model substitution for workers was used.

Base: PR #19 `phase2/r3-supervisor`, R6 end HEAD
`001100ad4c19b8f73a5697c9f45949006775451e` (local == remote at round start;
PR OPEN; required CI at start: check/libretro/android PASS, licenses FAIL).
Same anonymous BIOS + Disc 1 as R6, read-only local use; no disc/BIOS bytes
were copied into this repository or any artifact of this round.

## Baseline reproduction (Phase 1, same conditions as R6)

- 812 frames: cycles 169,166,413; instructions 128,746,953; SWI 158; FIQ 1,365;
  Undefined 0; CD commands 107; sectors 73; XBUS DMA 12; final PC `0x284e8`
  usr; `dsp_instructions=0` (DSP stats field; audio_samples 596,819 are
  silence pushed by the DAC latch path). R7 re-runs at 812 f (before and
  after the CR-R6-01 fix) are bit-identical in these counters, and the run
  is deterministic across repeated executions at this HEAD.
- Folio banners (operamath, graphics, audio, eventbroker) appear in the
  boot diagnostics by f400, yet SWI activity stops after ~f230 and the
  Operator task spins at `0x284e8` (755+ frames). Item-table entries 1..5
  are never created; only chunk 0 (`0x1ffc00`, written f210 PC `0x19d80`).

## CR-R6-04 DSP execution path (P0) — finding

The DSP **is** connected in the normal execution path:
CPU cycles → `bus.tick` (`crates/replay3do-core/src/bus.rs:1023`) →
`clio.tick` (`crates/replay3do-clio/src/lib.rs:501`) → `dsp.tick`;
`REG_DSP_START_STOP` (0x17FC) reaches `dsp.set_running` (clio lib.rs:492);
AudioFIQ (INT0 bit 11) is raised only when the DSP program writes its INT
register (clio lib.rs:502-510). In the real run, however, the guest makes
**zero accesses to the CLIO DSP window** (offsets >= 0x1700, MMIO trace
f400) and `dsp_instructions` stays 0: the audio folio's init task never
uploads/starts a DSP program. This matches the RAM comparison below
(FIQ handler registrations for bits 11+ exist only in the reference run).
Conclusion: DSP non-execution is a **downstream effect** of the same
blocked folio/task progress as the Operator spin, not an independent
missing clock connection. No DSP forcing was added (none is justified).

## CR-R6-05/06/07 Operator stop causal analysis — bounded, not closed

New evidence this round (numeric traces and guest RAM dumps only):

1. The kernel FIQ handler runs timer3 (bit 9) dispatch to completion
   (handler at `0x21ea8` → callback `0x1fd5c` timer-tick → scheduler check
   → context restore at `0x18620`) and always returns to the spin task.
   CPU FIQ entry/return banking is exercised by existing CPU tests
   (`arm.rs:551-587,631-648`); no defect was proven there.
2. Guest RAM at f400 vs the reference emulator's f400 RAM dump: kernel
   globals (`0x26e30` block) and the FIQ handler table
   (`0x26f50`/`0x1ff9c0`) are **identical** except: (a) handler-table
   entries for bits 11+ (AudioFIQ/MADAM) registered only in the reference;
   (b) item-table chunks 1..5 (`0x26bc4`+) populated only in the reference;
   (c) two flag words (0x26ed0 tick-adjacent, 0x26ee0: ours `0x80`,
   reference `0x300`); (d) a handful of saved-context pointers in
   wait-queue structs. Boot/first-CPU-command timing also differs
   (first CD command ~cycle 6.38M here vs ~1.82M reference; steady
   1-sector READ interval 283,475 cycles here vs ~112,392 reference),
   but timer-scan cadence was verified equivalent to the reference
   (slot = 2 ARM cycles, full scan ≈ 66 cycles, decrement-once-per-scan
   per timer in both models).
3. First causal divergence remains **UNKNOWN at instruction level**,
   bounded to FIQ-handler dispatch/task-ready state during the OpenFolio
   send (SWI `0x10024` at f215): the PrivServer/audio-folio init tasks are
   never readied in ours. No product-code change for the boot stop is
   justified by current evidence; forcing interrupts, wakeups, PC or
   memory writes remains rejected.

## CR-R6-01 pbus FIFO save state — REPRODUCED AND FIXED

W5 analysis + a new regression test (`restore_preserves_partially_consumed_pbus_fifo`)
proved the defect: after a partial DMA8 consume, save/restore rebuilt a
full FIFO (`[0x91,0x00,0xFF,0xFF]`) instead of the remainder
(`[0xFF,0xFF]`), replaying consumed bytes. Fix (save-state v9):

- `SaveState` gains `pbus_fifo: Option<Vec<u8>>` (exact remainder);
  `from_bus` records it; `validate` caps it at 64 bytes.
- `apply_state` restores the remainder verbatim when present and falls
  back to `refresh_pbus()` for migrated states (`None`).
- v6/v7/v8 decode unchanged through explicit legacy structs
  (`SaveStateV8` added); v8 migrates with `pbus_fifo: None`.
- Manual local verification (not an in-repo fixture; review R7-03): a
  genuine v8 state produced by the R6-end binary (`001100a` worktree,
  CLI `run --save-state`, no disc) loads in the new build and re-saves
  as v9. The automated in-repo evidence remains the synthetic-layout
  `version_eight_state_decodes_without_fifo_remainder` test.
  Frame-boundary behaviour is unchanged (the FIFO is refilled every
  frame; the preserved remainder only matters for mid-frame saves).

## Other CR dispositions

- CR-R6-02: v8 genuine-binary fixture verified (above); v6/v7 covered by
  R5-era fixtures from past HEADs. No redesign.
- CR-R6-03: no change (legacy connection inference kept).
- CR-R6-08: reproduction repeated at same HEAD/conditions; counters
  identical across runs and across the CR-R6-01 fix (see above).
  Nondeterministic elements: none observed in the 812-frame counters.
- CR-R6-09: CD/XBUS/DMA candidates recorded by W4 (synchronous DMA
  completion, pacing boundaries); none proven causal for the Operator
  stop. Boot READ cadence difference noted above as an observable.
- CR-R6-10: independent review (below) is given the literal diff
  (base `8eaa1c3`, R6 end `001100a`, this round's HEAD) via git in the
  target worktree; reviewer is a separate read-only session.
- CR-R6-11 licenses: unchanged FAIL (12 first-party crates lack license
  metadata). No metadata fabricated, no deny exceptions added. Owner
  decision still required; does not block boot investigation.
- CR-R6-12/13 Evaluator/Enforcer: no new evidence input this round;
  recorded as NOT RUN (not PASS). Existing gate files unchanged.
- CR-R6-14: worker model `opencode-go/iceman-contributor-free` confirmed
  in the Pi model list; actual runtime reported by subagents matched.
  Free-tier billing metadata could not be independently confirmed from
  the harness; recorded as UNKNOWN beyond the model-id listing.
- CR-R6-15: final required CI must be read from the pushed HEAD's
  checks; see PR. (Locally: licenses FAIL as above, all other gates pass.)

## Quality gates at this round's HEAD (local)

- `cargo test --offline --workspace`: 585 passed, 0 failed (583 R6 + 2 new).
- `cargo fmt --all -- --check`: PASS.
- `cargo clippy --offline --workspace --all-targets`: PASS (existing warnings).
- Release libretro build: PASS; libretro ABI: 25/25 symbols.
- `cargo deny check licenses`: FAIL (pre-existing, see CR-R6-11).
- Real BIOS/disc run (812 f, twice): identical counters, no regression;
  still spins at `0x284e8`; no title screen/input/gameplay reached.

## Independent review

Completed at `cd3f68a` by a separate read-only reviewer session
(`opencode-go/iceman-contributor-free`): **APPROVE_WITH_FOLLOWUPS**,
0 MERGE_BLOCKER, 3 P2 findings (R7-01 stale savestate doc, R7-02 missing
oversized-FIFO negative test, R7-03 manual-vs-automated evidence wording),
all addressed in the follow-up commit. Limitation recorded: the reviewer
environment had no shell/git, so it reviewed full file contents at HEAD
plus the working-tree diff check rather than executing the literal
`001100a..cd3f68a` git diff; the range diff is available on the PR.

## Verdict

PARTIAL_CHECKPOINT: Operator root cause bounded but not proven; no boot
fix claimed. CR-R6-01 fixed with regression test. Next priority: paired
instruction-level trace of the FIQ handler's task-ready decision
(ours vs reference) at the OpenFolio send, and the boot CD cadence gap.
