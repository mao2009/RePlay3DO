# Round 30 — Boot recovery & observability recovery

Status: PARTIAL_CHECKPOINT (D) + OBSERVABILITY_RECOVERED (B5) +
REFERENCE_VALIDATED, limited (B4). No boot breakthrough (B1/B2 not claimed),
no root cause established (B3 not claimed), not merge-ready (C not claimed).

## Start state vs report values

- Session worktree initially: branch `mao2009/filefish`, HEAD
  `8eaa1c3ec318bf3dc267da6ac2aa01d6d1b2b285`, clean. This differs from the
  Round 29 report values (HEAD `05c1d18dd0bc69da8687fa346f62929acc74ec90`,
  local `main` `e78b78faafb49164942cfaa30645bbfb7d031ef0`): the Round 29
  integrated branch is a descendant line of the session branch, and `main`
  was verified unchanged. A Round 30 branch `phase2/r30-boot-recovery` was
  created from the reported Round 29 HEAD `05c1d18…` and used for all work.
- Supervisor executed model: `muse-ember-1.1` (Pi session), **not** the
  first-choice `gpt-6-luna`. Recorded as a deviation; no session restart
  was performed.
- Related open PRs (checked) are all pre-existing investigation branches;
  none was modified. Related issue: #17 (Operator obstruction).

## Agents and models

| Role | Requested | Executed (runtime-confirmed) | Notes |
|---|---|---|---|
| Supervisor | gpt-6-luna | muse-ember-1.1 | deviation recorded above |
| Worker A Observability | opencode-go/iceman-contributor-free | same | synthetic probes, no files changed |
| Worker B OS contract | Beam | opencode-go/beam-contributor | free-tier status not independently verifiable from the model list; billing UNKNOWN, no paid fallback invoked by the supervisor |
| Worker C Reference | opencode-go/iceman-contributor-free | same | 5DO runs only, no repo edits |
| Reviewer | opencode-go/iceman-contributor-free | same | separate read-only session |

No `hy4-flash`, no GLM, no automatic routing, no unlimited retries. One B
launch was stopped and relaunched on the correct model (see deviations).

## Phase A — observability (Worker A + Supervisor verification)

OBSERVED (synthetic probes at API level, plus code reading):

- `Arm60::pc()` returns raw r15 (instruction address); `reg(15)` reads as
  pc+8 (pipeline). Breakpoints are evaluated in `before_step()` against
  live pre-execution state; SWI-call args are read in `after_step()` from
  post-exception-entry CPU (r0–r3 unchanged by entry, mode/banked seen).
- **Mismatch mechanism reproduced:** under the boot ROM overlay, the CPU
  executes at logical PC < `ROM_BASE`, but after-step trace events (SWI
  calls, instruction trace) report the ROM-aliased PC (logical +
  `ROM_BASE`) via `trace_pc` in `Machine::step_hooked`. A breakpoint
  registered at the trace-reported (aliased) PC therefore never hit a
  logical-PC comparison. This explains the Round 29 symptom class
  (SWI event vs `PC=0x3FA10` breakpoint disagreement; 0x3FA10 is inside the
  aliased range for a logical 0xFA10).

Fix (observability only, no guest-behavior change): `before_step()` now
accepts a breakpoint address equal to the logical PC **or** its ROM-aliased
PC while the overlay is active and the PC is inside the 1 MiB ROM window;
ignore-once is honored for both spellings; the emitted breakpoint/stop
address remains the logical PC. Regression tests:
`breakpoint_accepts_rom_aliased_pc_under_overlay`,
`rom_aliased_breakpoint_does_not_match_without_overlay`.

Residual observability risks (FOLLOW_UP): `ExceptionReturn` events still
carry the aliased `pc_before` while `SwiReturn` carries the logical target;
`step_hooked`'s trace aliasing gate (`pc < ROM_BASE`) is broader than the
new breakpoint gate (`pc < 1MiB`). Unify the envelope-PC namespace policy in
a follow-up.

## Phase C — reference normal system (Worker C, 5DO)

Fresh bounded 5DO runs (3000f and 15000f with an input script), oss-3do-bios
fixed build, MEDIA-A Disc 1, fresh NVRAM, NTSC auto:

- OBSERVED (kprint): BIOS boot → kernel handoff → FileSystem init →
  FS cache enabled → lmadm validating/clean → Operator/graphics/audio
  module banners.
- OBSERVED (frame artifact): game-UI frame at 15000f, pixel-identical to
  the previously verified baseline frame. The worker did not visually
  inspect pixels; classification rests on the identical artifact plus prior
  verified reports. Game-module load / control transfer are INFERRED, not
  symbol-proven.
- NOT_VERIFIED: input response (A-button script produced no frame-hash or
  NVRAM difference vs no-input baseline), audio (no capture), save/load.

This establishes a limited same-BIOS normal system (B4-limited). A paired
comparison is only valid with byte-identical BIOS, same disc, same initial
NVRAM; the Round 30 paired run below used exactly those conditions.

## Phase D — paired RePlay3DO run and first semantic stall (Supervisor)

Same BIOS bytes (oss-3do-bios fixed), same MEDIA-A disc, 1200 frames,
debug build: 209,576,633 instructions, 0 unmapped reads; exit frame only
3.3% non-black (5DO is at 100% by frame 1500). Event trace
(SWI call/return/unmatched, 456 events retained, 0 dropped):

- OBSERVED: SWI services flow normally for most numbers (206 calls,
  201 matched returns), but a nested chain opened at frames 213–220 —
  `0x1001d` → `0x30002` → `0x10024` → `0x30000` → `0x10001`
  (r0=256, r1=64, logical call PC 0xD924, aliased trace PC 0x3D924) —
  **never unwinds through frame 1200**. A second `0x10024`/`0x10025` pair
  opens at frames 812–813 and also remains open. 49 `swi_unmatched`
  returns to the Operator task region (0x284E8–0x284F4) are scheduler
  resumption returns, not SWI returns.
- INFERRED: the first missing milestones are FS-cache enablement / lmadm
  completion (present in the 5DO kprint, absent as observable progress in
  RePlay3DO), leaving the blocked folio-service chain suspended.
- UNKNOWN: whether the chain is blocked on an undelivered signal, an
  item/folio resolution failure inside the handler, or CD/IRQ completion
  semantics. Note r0=256 for SWI 0x10001 in this paired run (Round 29 saw
  r0=8 under different, unspecified BIOS conditions — conditions differ,
  so values are not directly comparable). Mere divergence from the
  reference (e.g. item-table chunk counts reported in the earlier
  operator round) is not treated as bug proof.
- HYPOTHESIS (ranked, falsifiable): (H1) the innermost service waits for a
  signal/completion that RePlay3DO never delivers — test: watch the
  handler's wait target and signal bits vs 5DO; refuted if the handler
  returns an error code at the guest level. (H2) item/folio resolution
  inside the handler fails (r0=256 → chunk 2 in the earlier kernel
  layout) — test: trace the handler's table accesses; refuted if the
  resolution succeeds and the wait is signal-based. (H3) CD completion
  pacing — test only if H1/H2 evidence points at device completion.

Diagnostics used forced nothing: no forced branches, signals, or PC
rewrites. The stall localization above is from unmodified guest execution.

## Product change

Only the observability fix described in Phase A (debugger breakpoint
namespace) plus its two regression tests. No CPU/device/timing change, no
BIOS/game-specific hack, no forced SWI/signal behavior.

## Gates (this HEAD's working tree pre-commit)

- `cargo fmt --all`: applied, clean.
- `cargo clippy -p replay3do-core --all-targets`: completes; warnings
  pre-existing, none in the changed lines.
- `cargo test -p replay3do-core`: 281 passed (breakpoint-filtered run:
  6 passed including both new tests).
- `cargo test --workspace`: 623 passed, 0 failed.
- libretro build/test, analyzer gates, license gate, Required CI:
  NOT_RUN in this round (recorded, not claimed as passed).

## Independent review

Separate read-only Iceman reviewer on the working-tree diff vs base
`05c1d18…`: **APPROVE_WITH_FOLLOWUPS** — MERGE_BLOCKER 0, MINOR 1
(>1MiB overlay alias collision; fixed by narrowing the alias gate to the
1 MiB ROM window, with the overlay-off test added), FOLLOW_UP 2
(ignore-once-across-alias test gap; logical-vs-registered stop-address
semantics). Supervisor verified each point against the code.

## Not done / next round priorities

1. Identify what the blocked chain waits on: trace the innermost handler
   (guest kernel at logical PCs around the 0x10001 call) for its wait
   object/signal mask, and compare signal delivery in 5DO at the same
   milestone. Test H1 before H2.
2. Capture RePlay3DO diag/kprint-equivalent output during boot so
   FS-cache/lmadm progress becomes directly observable instead of inferred
   from frame divergence.
3. Unify envelope-PC namespaces (ExceptionReturn vs SwiReturn; trace_pc
   gate vs breakpoint gate) and add the ignore-once-across-alias test.
4. Through the (now trustworthy) breakpoint path, re-run the Round 29
   SWI-condition experiment under one pinned BIOS condition and record
   which namespace each number belongs to.
5. Audio/input/save-load verification on the reference side remains open
   (NOT_VERIFIED above); do not claim Alpha milestone (A) from boot
   progress alone.

Owner decisions needed: whether to merge the observability fix as-is
(review-approved, follow-ups tracked) ahead of any boot fix; preferred
pinned BIOS for all future paired comparisons.
