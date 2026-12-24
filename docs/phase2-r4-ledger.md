# Phase 2 Round 4 — ledger

Supervisor: `opencode-go/muse-ember-1.1` (`PI_MODEL=muse-ember-1.1`, verified).
Start HEAD `8d69b78` (= `origin/phase2/r3-supervisor`, PR #19 OPEN; CI at start:
check/libretro/android SUCCESS, licenses FAILURE pre-existing first-party).
End HEAD: this commit on `phase2/r3-supervisor` (code review pin: `4e63003`;
this ledger commit is docs-only on top).

## Supervisor verdict: PARTIAL_CHECKPOINT (condition D)

A: no. B1: no (Operator root cause not causally resolved). B2: no (CR-R3-05 ARM60
hardware semantics remain unconfirmed and CR-R3-07 pbus data path unmodelled;
also recorded worker failures below are not worker convergence). B3: no
(enforcer fix is an open upstream PR, evaluator evidence-verification issue is
filed but unfixed upstream). C: no (locally runnable work — the FIQ-handler
trace experiment — remains). D: yes, progress is real and preserved remotely.

## Worker / model record (honest)

Free-model verification: `pi --list-models` + OpenRouter `/api/v1/models`
(pricing prompt=0) for `:free` ids. Beam Contributor (first choice) returned
429 on every probe/attempt this round. OpenRouter free daily quota was
exhausted mid-round (`free-models-per-day-high-balance`, remaining 0).

| Worker | Designated/used model | Outcome |
|---|---|---|
| B DMA8 | `openrouter/z-ai/glm-5.3:free` → 429 Decart at launch; relaunched `openrouter/recursive/flint-v1.1:free` | **Partial.** Produced the exact-spec core diff (run_dma8 clamp + XBUS doc move + savestate v7/migration, 66+/47−); 30-min timeout before tests. Supervisor verified diff, kept it, added all regression tests (~240 lines). Counted partial, not complete. |
| A/A2 Operator | `openrouter/particle-ai/particle-1:free` 429 fleet → `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free` timeout, no file → `opencode-go/iceman-contributor-free` timeout, no file | **Failed (no output).** Supervisor performed the analysis (bounded trace extracts) — recorded as supervisor work, not Worker A. |
| C/D (wave2) | `opencode-go/iceman-contributor-free` | **Failed (timeout, no diff).** Supervisor implemented CR-R3-05 and trace old_value directly; not counted as worker output. |
| F review | `opencode-go/iceman-contributor-free` (read-only, edit/write excluded) ×2 | 429 overloaded both times. Fallback: independent read-only **reviewer subagent session** (same model `muse-ember-1.1`, separate session/context — permitted by global policy; free-model attempts documented above). `APPROVE_WITH_FOLLOWUPS` at `d0065e7` (2 MINOR), fixes `4e63003`, re-review **APPROVE** (0 findings). |
| E evaluator/enforcer | supervisor-run with upstream binaries | Enforcer reproduced + fixed upstream (PR below); evaluator run with real R4 events (below). |

Probes that failed and were not used: `nemotron-3-ultra-550b-a55b:free` (404
account route), `google/gemma-4-31b-it:free` (429 upstream),
`prime-intellect/intellect-4:free` (429), `subq-savant-1.4-free` (410
deprecated). No `openrouter/free` auto-routing used anywhere; no paid model
used for worker implementation. No ROM/BIOS/disc bytes were sent to workers.

Supervisor correction cost: Worker B tests, all of C/D/A-analysis/E fixes, and
integration were supervisor-authored after worker timeouts — supervisor
correction time dominates this round; free-model long-task reliability via
`pi -p` was poor (2 completions-with-output of 7 launches: B partial, none
complete).

## CR-R3-01..12 disposition

- **CR-R3-01 FIXED** — `run_dma8` is one clamped slice fill (≤ RAM size);
  `i32::MAX` test completes promptly, writes only to RAM end.
- **CR-R3-02 FIXED (model-documented)** — fill is exactly `4+length` bytes;
  lengths 0,1,2,3,4,5,7,8 tested with no-over-write byte checks. Unaligned
  guest hardware behaviour remains unconfirmed (comment states the byte-count
  model choice).
- **CR-R3-03 FIXED** — dest masked to 24 bits in-register, writes clamp at
  `ram.len()` (no wrap into low RAM), beyond-RAM/unaligned/RAM-end/progress
  u32-wrap tested.
- **CR-R3-04 FIXED** — `STATE_VERSION` 7; v6 decode migrates **only** the
  all-zero DMA8 pattern to the idle sentinel; legitimate `LEN=0` with
  programmed dest/progress preserved (v6 and v7 tests).
- **CR-R3-05 MITIGATED, semantics OPEN** — comments now state ARM60 empty-list
  behaviour is UNCONFIRMED; matrix test pins current behaviour across
  P/U/W×LDM/STM, cond-fail NOP, user-mode SPSR/LR. Not hardware proof.
- **CR-R3-06 FIXED** — bus-level INT1→INT0-bit31→FIQ integration test through
  mask set/clear, pending clear, INT0 coexistence.
- **CR-R3-07 PARTIAL** — instant-completion model retained (no evidence for
  async timing in traces; same-condition 812-frame run identical before/after
  DMA8 refactor). pbus FIFO real-data path still unmodelled (0xFF fill) —
  FOLLOW_UP.
- **CR-R3-08 FIXED** — independent review + re-review APPROVE at `4e63003`
  (see table; reviewer session model recorded there).
- **CR-R3-09 RESOLVED (analysis)** — `docs/phase2-r4-operator-analysis.md`:
  item-table divergence = effect; timer15-bit3 and INT1 refuted as sole
  causes with trace evidence; spin word proven never kernel-written in ours.
- **CR-R3-10 FIXED** — XBUS DMA doc block moved back above `xbus_dma`.
- **CR-R3-11 RESOLVED** — measured `--list` count at `e52c901` = **545**
  (clean worktree, separate target dir). R2's "556 by crate sums" was a
  counting error; no tests were deleted (`e52c901..6866593` is docs-only;
  static `#[test]` counts 545→545→549 across R3, +4 real additions).
  Current method cross-checks: list count = runtime sum = **559**.
- **CR-R3-12 OPEN (BLOCKED_LICENSE)** — `cargo deny check licenses` fails only
  on the 12 first-party crates (no `license` field, no LICENSE file added —
  Owner MIT approval still pending). No new dependencies; provenance audit
  (`docs/license-audit.md`) unchanged. CI licenses job will remain red until
  Owner decision; not reported as passing.

## Operator (Issue #17)

Root cause NOT resolved. New proven facts and the discriminating handler-trace
experiment are in `docs/phase2-r4-operator-analysis.md`. No forcing hacks used.

**Round 5 documentation correction (CR-R4-09/10/11):** the bit31 label in
`docs/phase2-r4-operator-analysis.md` §Proven facts #5 was erroneous —
`0x20000089`/`0x20000009` set **bit 29** (`INT_XBUS_DMA`, 461/3,310 requests),
not bit 31 (`INT0_SECONDARY`, 299 requests, all `reason2=0x00000001`);
FiveDo `reason1` is the raw INT0 pending register including the derived bit31
summary. Pre-DMA8 RePlay3DO traces had bit29 but no bit31 (INT1 unimplemented);
post-DMA8 traces have both, with the frame-812 stop unchanged. CR-R3-09's
conclusion (INT1/bit29/bit31 refuted as sole causes) and the UNKNOWN causal
status stand; see `docs/phase2-r5-operator-analysis.md` and
`docs/phase2-r5-ledger.md` for the recount, corrections, and follow-up.
Game milestones unchanged: 1 Boot ROM ✓, 2 CD ✓, 3 Portfolio OS ✓,
4 Operator partial (OpenFolio fails), 5–10 not reached. R4 same-condition run
(local Disc 1 anonymised, BIOS sha256 `fe3b89f4…`): 812 frames → PC `0x284e8`
usr spin, `cpu_swi=158`, `xbus_dmas=12`, `cpu_undefined=0` — identical stop.

## Evaluator / Enforcer / upstream

- Evaluator (real R4 events at HEAD `4e63003`, `--git-repo --base 8d69b78`):
  net **+2** (docs-handoff only), termination **Continue**,
  completion_allowed=false. Test/runtime/review evidence supplied via JSON
  stays `SelfReported` → constraints UNKNOWN; filed upstream:
  **agent-evaluator-rs#16** (evidence-at-HEAD verification path).
- Enforcer probe (fresh repo): before fix `merge`/`push_main`/`unknown_op_xyz`
  → `ALLOW_NOT_PROTECTED`. Fix (fail-closed `DENY_UNKNOWN_OPERATION` when
  `deny_by_default`) implemented in worktree, upstream tests pass (77),
  before/after probe verified, upstream **PR mao2009/agent-enforcer-rs#9**
  (not merged; no owner approval claimed). Remaining ENF items (audit
  forcing, per-worker path scope enforcement at runtime) still OPEN upstream.

## Quality gates at `4e63003` (supervisor-run)

- `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets`
  PASS (pre-existing warnings only); `cargo test --workspace` **559 passed,
  0 failed** (list count 559); release libretro build OK; ABI script:
  25/25 symbols. Android build: CI job (NDK-dependent, reported by CI itself).
- `cargo deny check licenses`: FAIL first-party only (CR-R3-12 above).
- No tests deleted/ignored; no warnings suppressed for new code.

## Carry-forward

1. Operator: run the handler-trace experiment in the analysis doc §Discriminating
   (see also the corrected bit29/bit31 and pre-/post-DMA8 observations in
   `docs/phase2-r5-operator-analysis.md`).
2. CR-R3-07: pbus FIFO data path + DMA8 completion timing vs reference.
3. CR-R3-05: obtain ARM60 empty-list evidence or keep UNCONFIRMED tracking.
4. CR-R3-12: Owner MIT/LICENSE decision (external).
5. Upstream: enforcer PR #9 review/merge (owner), evaluator issue #16.
6. Worker reliability: free long-task `pi -p` launches mostly timed out;
   prefer shorter chunked worker tasks or subagent sessions next round.
