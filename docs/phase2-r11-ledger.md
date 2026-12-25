# Phase 2 Round 11 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: Lane A/B/D `opencode-go/hy4-flash` (Owner-approved for hard tasks;
actual model confirmed in fleet status per run), Lane C
`opencode-go/iceman-contributor-free`; independent reviewer
`opencode-go/hy4-flash` (Hy4, actual model as reported by reviewer).
Free-tier billing: UNKNOWN (Hy4 cost: no metered billing data available).
Hy4 cost: no independently metered billing data available (UNKNOWN);
model IDs verified in `pi --list-models` (`opencode-go/hy4-flash` exists).

Base: PR #19 R10 end `9f75fb9`. Evaluator policy was prepared and frozen in
commit `e315236` BEFORE the evaluated session: mission
`replay3do-round11-operator`, file sha256
`a19d3859d80bb9a61bf6105d128a89f044f554918e4b2ef2d15e4222fd2f1b72`,
canonical digest `sha256:adceec03b52b7b4825387a75da53500e69666843ddd8aa312bf6bb7360bfb483`.
Unchanged afterwards (re-verified at gate). Gate base = `e315236`;
full range from `9f75fb9` is CI/review scope (disclosed).

## CR-R10-01 Lane A: S/I/N timing experiment (isolated, NOT integrated)

Worktree `/tmp/r11-exp-sin` (detached `e315236`), `arm.rs` only (+112/-5),
own implementation from behavioral facts in Arm60.cs (S=1 line 28, I=1
line 29, N=4 default line 87; per-class charges cited in
`/tmp/r11-laneA-results.txt`). Charging: `instruction_cycles(insn)` per class
(ALU 1, reg-shift +I, PC-write/MRS/MSR +I+N, MUL data-dependent, SWP/halfword
+2N+I, LDR +N+I, STR +-S+2N, LDM n+5, STM n+7, branch/SWI +S+N) +
ROM fetch wait (fetch_cycles-1, DRAM counted in base S). Exception entry:
1 + vector fetch wait (Arm60.cs charges S only; datasheet 2N+I not used).

A/B (Psychic Detective Disc 1, oss BIOS, --no-audio):
| run | cycles | instructions | SWI | FIQ | CD cmds | final PC |
|---|---|---|---|---|---|---|
| baseline 400f | 83,333,217 | 42,917,273 | 158 | 486 | 99 | 0x28518 |
| experiment 400f | 83,333,228 | 9,447,342 | 158 | 381 | 99 | 0x28524 |
| experiment 812f | 169,166,424 | 25,903,909 | 158 | 1,255 | 107 | 0x2851c |

cpu_cycles is pinned by the frame clock budget in both models (not a
discriminator). Experiment throughput 8.82 cycles/instr vs baseline 1.94 and
reference ~3.94 — the experiment OVERSHOOTS reference throughput ~2.2x
(ROM fetch wait double-counts against their bus model; N=4 default used,
datasheet N=2 untested). Boot progress identical (SWI 158, still spins).
CPU unit tests: 33/33 pass unmodified in experiment worktree.

Judgment: H1 has two senses — (a) Lane A's H1 'fetch-only charging
under-models per-instruction CPU time' is SUPPORTED with caveat (throughput
changes materially, accuracy unproven); (b) H1 as 'timing model causes the
Operator stop' is weakened: the integrated timing change does NOT break
the stop. Both agree there is no breakthrough. H6 (fetch-only charging is not
ARM60 timing) — OBSERVED nonconformity, but the experiment as implemented is
not spec-validated enough for Condition-II integration (overshoot, ROM wait
model crude). Decision: NOT integrated; experiment retained in isolated
worktree as evidence. B2 not claimed.

## CR-R10-02/07 Lane B: folio semantic synchronisation (Hy4 scout)

- All 13 ref SWI 0x10024 calls use an identical 7-instruction thunk
  (`FolioOpenArgs {1, name, 0}` on stack, r0=type, r1=&args).
- First ref call (0x59838, type 0x104) searches "Operamath" (name literal at
  `0x595e0` in word-reversed encoding; verified bytes). Ours searches
  "Operamath" (type 0x104, `0x28b9c`). **Semantic alignment confirmed**:
  R9's offset-379 list-walk difference is a same-folio comparison.
- Ref callers classified: 0x59838 startup (Operamath), 0x74b3c dynamic-name
  (0x10f), 0x61f70 "cd-rom" (0x10f), 0xb0aec game-side (Operamath/Graphics/
  audio/timer…). Ours 0x34580 is the Operator-loader equivalent (0x104).
- Second-node registration: generic list insert at `0x1419c-0x141b4` runs
  1051 times in ref102; first hit list base `0x1dd018`, node `0x1dab00`,
  lr `0x2121c`. The specific Operamath node registration write was NOT
  captured (ref trace has no register columns; precise missing-capture
  statement in worker report). `0x28b9c`/`0x410d4` are name literals, not
  node addresses (correcting R10 wording).
- `0x268fc`: still not compared at target level (pointer values differ by
  allocation); effect on selection UNKNOWN.

First observed divergence (strengthened): Operamath folio-list walk —
ours terminates after 1 node, ref continues (SWI-relative offset 379,
`0x18ff4 TEQ r6,r5`). First causal divergence: still NOT claimed.

## CR-R10-03/06/08/10 Lane C diagnostics (committed `15364d7`)

- New regression test `instruction_byte_limit_default_raise_and_cap`
  (default effective limit, raise effect, MAX cap, zero disables) +
  eviction-count assertion in existing byte-budget test (7 evictions).
- `Debugger.instructions_evicted` counter (reset on trace start, incremented
  on ring eviction), exposed as `instructions_evicted` in trace JSON.
- Quantified (218f): retained 798,915 (64MiB) → 3,195,660 (256MiB budget);
  evicted count now reported instead of silent. Diagnostics-off perf:
  NOT RUN (no benchmark this round); guest-state equality default-vs-raised
  verified in R10 and unchanged by this commit (counter/summary only).

## CR-R10-04 Lane D evaluator evidence (Hy4 scout)

Findings: only engine adapters (git, file-hash verification) produce
observed/verified without trust flags; `--evidence`/`--analyzer-report`
entries are self_reported unless policy `[evidence] trust_*` is set (Owner
trust decision). No legitimate observed path exists for test/runtime/review
evidence without either evaluator changes (out of scope) or the Owner trust
decision. Gate at final HEAD therefore expected EvidenceRequired; a
CI-derived analyzer-report JSON (gh API → tool/exit_code/head_sha/findings)
is supplied as self_reported data, not disguised. (The caller JSON declares
observed=true; the evaluator downgrades it to self_reported under the frozen
policy — no exploit.) No trust flags added.

## CR-R10-05 worker operations

Specified models were mis-launched twice (fan-out top-level model override);
detected via fleet status, stopped, relaunched with correct per-run models
(Hy4 confirmed actual for Lane A/B/D). Lane C (iceman) succeeded; Hy4 lanes
succeeded within checkpoint waits. Supervisor substitution used only for
launch correction (no technical substitution counted as worker success).
Token usage: Lane B 118k tokens / 38 turns (reported); others UNKNOWN
(not exposed per-run beyond fleet token counters where shown).

## Product changes this round

- `15364d7`: diagnostic tests + evicted counter/summary (no guest semantics).
- No HW/boot product change. S/I/N experiment NOT integrated (see Lane A).

## Quality gates

Workspace tests: 591 PASS (590 + 1 new; none deleted/skipped), fmt PASS,
clippy PASS (existing warnings), libretro release PASS, ABI 25/25,
licenses FAIL (pre-existing). Baseline 812f counters unchanged
(product behaviour untouched). Evaluator gate: see final report.

## Verdict

PARTIAL_CHECKPOINT: mandatory S/I/N experiment executed — timing change
alone does not break the stop (H1 weakened), integrated model overshoots
and is not spec-validated for integration (H6 remains an open spec task).
Folio alignment now semantically proven (both search Operamath, type
0x104); registration event of the second node still UNKNOWN. Next: capture
ref registration write with register-bearing trace (stop-pc at insert
stores with name-pointer value), and refine timing model (N=2 datasheet +
bus wait model without double-count) as an isolated experiment.
