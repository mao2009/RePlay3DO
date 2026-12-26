# Phase 2 Round 24 — Supervisor ledger (ABORT branch root-cause attempt)

Base: `59adfdd99c21749df292329198f4ed603fd950c7` (`phase2/r23-integration`)
Integration branch: `phase2/r24-integration`

## Start state (measured)

- `origin/main` = `e8301671...`, `origin/phase2/r23-integration` = `59adfdd...` (matches spec)
- PR #19 OPEN at `533065e3...` on `phase2/r3-supervisor` (unchanged this round)
- Supervisor model: specified `opencode-go/muse-ember-1.1` = actual executing model (PI_MODEL) — no diff
- Opera `dev/replay3do-trace` @ `a2a5859151a40d94bca7103a021a7812c49b7c68`, worktree clean at start and after every pass
- Owner filefish worktree untouched

## Model incident (recorded, corrected)

The first parallel Worker launch omitted the per-task `model` field, so both workers
inherited the supervisor model (`muse-ember-1.1`) instead of the specified free model.
Detected within ~2 minutes via run status: Worker A's run was interrupted before any
commit (worktree clean); Worker B's draft commit (`7d4831a`, branch
`phase2/r24-b-quality`) was quarantined as untrusted and NOT integrated. Both workers
were relaunched with explicit `opencode-go/iceman-contributor-free` (verified in run
status) in fresh/clean worktrees. No 429s. Additional billing for the brief wrong-model
Worker B run: UNKNOWN (supervisor subscription; no separate API billing observed).
The integrated Worker B code (`8742bd5`) is the iceman redo, independently converged
on the same CR23-01 defect/fix shape as the quarantined draft.

## Worker B (CR23-01/02/03/05) — integrated `8742bd5`, supervisor-verified

- CR23-01: **proven defect, fixed**. Oversized (>32KiB) content NVRAM: load maps only
  the 32KiB window; guest-write save previously truncated the file to 32KiB, destroying
  the tail. Fix: same-path saves to an oversized source write the 32KiB window in place
  without truncation (`source_oversized` flag in `nvram.rs`); other saves canonical.
  Regression: `oversized_content_save_preserves_tail_bytes`. Residual: explicit
  save-to-different-path writes canonical 32KiB (tail not copied) — documented contract.
- CR23-02: **non-issue / safe-side contract confirmed**. Only missing/empty/regular-size-zero
  auto-format; size-anomalous all-zero images (1B, short, oversized) are preserved.
  Matrix tests added; no auto-format expansion.
- CR23-03: **R23 RMW fix holds** for tested cases; audit found one genuine residual gap:
  latched poll reset bit3 could be dropped by unrelated subword RMW. Assigned to Worker A
  (cdrom/bus owner) and fixed there (below). No other bus/cdrom defects found.
- CR23-05: **contract confirmed, FOLLOW_UP**. dirty semantics unchanged; no in-repo
  tracking issue exists for CR22-05/CR23-05 (searched); transfer candidate recorded in
  the B ledger only (no GitHub issue created).
- Supervisor runs: nvram subset 23 PASS, xbus 22 PASS (B worktree), then nvram 23 PASS on integrated HEAD.

## Worker A (CR23-04 ABORT branch) — 10 iterations, narrowing with one retracted claim

Full evidence: `docs/phase2-r24-a-ledger.md`. Product change integrated: poll bit3 latch
fix only (`142b6d5` = A-branch `b592327`). No ABORT-path fix.

Iteration findings (abbreviated):
1. ABORT gate is in send routine `0x31438`: poll/status byte `0x10 != 0xFF` -> case-3 ABORT.
2. Entry via `item+0xff` state 0xb->0xc (`0x32260`) at frame 512 (fixed BIOS).
3. Command-stream diff (Opera harness vs RePlay trace): first command Opera=`GET_STATUS 0x82`,
   RePlay=`READ 0x10...`; READ_ID retried 15x on RePlay. (RePlay side used `trace`; see correction.)
4. RePlay ROM appears to skip sel/poll-init and go straight to READ (first poll `0x10`).
5. Contradiction noted: pending `10 e3` response + poll latch mismatch (0x10 observed vs 0x1F expected).
6. Claimed packet#0 fixed by bit3 fix — **RETRACTED in iteration 7** (trace observer effect).
   Supervisor's trace-based spot-check of the same claim is likewise retracted.
7. Proved `trace` (event tracing) flips the ROM path depending on config; non-tracing `debug`
   is deterministic: READ path `0x3004d08` hit frame 31, `0x3004b40` (GET_STATUS path) not hit in 200f.
8. ROM gate localized: `0x3002734` compares BIOS struct `0x5000` (`[0x5000]==1`,
   `[0x5004]==0x4e3c4`, `[0x5008]==0x96`) and takes READ path.
9. Writer chain: struct written by ROM `0x3003a60` (frame 30) and `0x3004dcc` (frame 31);
   ROM reads the pre-queued `10 e3` response around the decision and steers to READ.
10. Any logging (trace events or eprintln) flips the gate to the Opera-like INIT path
    (sel/poll writes, GET_STATUS first, no pre-queued response). No in-core response seeding
    found. Conclusion: gate outcome is TIMING/observer sensitive — strongly suggesting a
    timer/wait-dependent ROM decision whose waited-for event/value differs under fast
    (untraced) execution. Exact event/value UNKNOWN; Opera gate values not yet captured.

Bit3 hypothesis (from CR23-03): guest ABORT gate does not test bit3 (compares ==0xFF only);
no subword poll writes observed before frame 512 in traced runs — REFUTED for this blocker,
but the latch-drop defect itself was real (code-proven) and is fixed with regression test
`xbus_poll_upper_lane_rmw_preserves_reset_latch_without_retrigger`.

SWI 0x10025: still FAILS. Supervisor non-tracing verification on integrated binary
(fixed BIOS, `debug --frames 1500 --break-pc 0x3fa28`): frame 812, registers.r[0]=0xD13D1014,
r[1]=0x93, r[14]=3, pc=0x3fa28, cpsr=0x20000010 usr, cpu_undefined=0. Matches Worker A.

## Outcome conditions (pending independent review)

- A ALPHA: not achieved. B1 BOOT_BREAKTHROUGH: not achieved (no S6; SWI unchanged).
- B2 HARDWARE_ADVANCED: achieved (CR23-01 tail-destruction fix + CR23-03 bit3 latch fix, both regression-tested).
- B3 ROOT_CAUSE_ESTABLISHED: not achieved (ABORT-branch emulator defect not proven; narrowed to timing-sensitive ROM gate at 0x3002734 / 0x5000 struct).
- B4 REFERENCE_COMPARISON_ESTABLISHED: achieved with caveats (packet#0 command divergence + gate localization; RePlay-side stream data partly trace-derived — non-tracing debug confirms READ-path vs Opera GET_STATUS-first boot outcome; Opera gate struct values still UNKNOWN).
- B5 REVIEW_BLOCKERS_RESOLVED: pending reviewer on final HEAD.
- C MERGE_READY: not claimed (Required CI NOT_RUN: `phase2/**` is not a CI push trigger and no PR was created).
- D PARTIAL_CHECKPOINT: achieved (B2+B4, B5 pending review).

## Next precise step (Round 25 start point)

Decode ROM struct `0x5000` semantics around gate `0x3002734` and writers `0x3003a60`/`0x3004dcc`
(disassembly + value origins; `[0x5004]=0x4e3c4` may be a timer/counter reading). Capture the same
gate values on Opera (harness PC trace in /tmp build, minimal perturbation, validated by outcome).
Hypothesis to test first: the struct encodes a waited-for timer/interrupt/CLIO event whose
RePlay value at the gate differs due to cycle timing of the poll loop — identify that event
supply path (CLIO timer/interrupt, CD busy/ready signaling) and compare cycle counts, not wall time.
