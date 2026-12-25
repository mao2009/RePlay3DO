# Phase 2 Round 10 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: `opencode-go/iceman-contributor-free` via Pi (fleet-confirmed).
Free-tier billing: UNKNOWN.

Base: PR #19 `phase2/r3-supervisor` R9 end `94687f5` (local == remote at start).
Same local BIOS + Psychic Detective Disc 1, read-only.

## Evaluator policy preparation (CR-R9-05)

Before the evaluated session (events) started, the policy was updated in a
dedicated preparation commit `ded85b8` (only `agent-evaluation.toml`):
mission `replay3do-round10-operator`, file sha256
`8894bdcbc9983bf17d736691f35499d6291d69b47b7dcc55eface70fd31b0816`,
canonical digest `sha256:7377d2153174004d14b31acf852319f328a022f050864521d6806da5193039a1`.
The policy was not modified afterwards (hash re-verified at gate time).
The formal gate is run with base = preparation commit `ded85b8`; the full
range `94687f5..HEAD` (including the preparation commit) is what CI and the
independent reviewer check. Gate outcome: see final report.

## Baseline (REPRODUCED, unchanged)

812 frames identical to R7–R9 (cycles 169,166,413; SWI 158; FIQ 1,365;
PC `0x284e8`). No product behaviour change this round except diagnostics.

## CR-R9-01 folio-name synchronisation (OBSERVED)

- Ours: at the folio-list walk (`0x18fc0`), r4 = `0x28b9c`; RAM bytes there are
  `"Operamath\0"` (verified in our RAM dump; neighbouring string
  `"graphics"` follows). The walk compares [node+0x10] pointer-equal first,
  then case-insensitive strcmp (`0x25db8`).
- Ref: `"Operamath\0"` exists at the same address `0x28b9c` (word-reversed
  dump view) plus copies at `0x410d4` (pointer holder at `0x43498`), `0x595e0`,
  and an unaligned occurrence at `0x1f2211`. No LE pointer to `0x28b9c` exists
  in the ref dump (ours has 6 BE holders), so the ref walk entry cannot be
  aligned by pointer equality from dumps alone.
- Conclusion: ours searches for "Operamath" (OBSERVED). Whether the specific
  ref SWI at `0x59838` searches the same folio remains UNKNOWN (call-site
  modules differ); R9's offset-379 difference is therefore reclassified as a
  list-length observation at analogous code, not a proven same-call divergence.

## CR-R9-02 folio registration reverse trace (OBSERVED/UNKNOWN)

- Ours inserts exactly one node into the list anchored at `0x26818` by f260:
  node `0x1fbb90` linked at f214 (PC `0x141ac`, `[node]=0x26818`), fields set
  f210–f214 (PCs `0x18a80`, `0x20634`, `0x2010c…`, `[node+4]=0x26e30`).
- Ref anchor `0x26818` shows only init/zero writes in the captured window;
  ref node addresses were not captured. Which folio the single ours node is,
  and which event registers the missing entry in ref, are UNKNOWN.
- New diagnostic capability (below) now captures the allocation-#5 return
  window (3 allocator STR occurrences in a 218f trace, previously 0).

## CR-R9-03 `0x268fc` re-evaluation

New observations: queue region at the aligned post-#5 instant differs only at
`0x268fc` (ours `0x1fea30`, ref `0x1fe930`). Contents at both targets were not
compared (NOT RUN); whether it affects later selection is UNKNOWN. The R9
"refuted" claim is narrowed: only the simple immediate form is refuted
(identical scheduler-visible memory at that instant); delayed cycle-model
effects remain HYPOTHESIS. Whole-model REFUTED is not claimed.

## CR-R9-04 ARM/3DO timing model inventory (OBSERVED, code-level)

Current RePlay3DO accounting (`crates/replay3do-cpu/src/arm.rs:645-655`,
`crates/replay3do-core/src/bus.rs:1011-1023`): each instruction charges only
`fetch_cycles(pc)` (DRAM 1, ROM 17); data accesses, LDM/STM element counts,
MUL early termination, branch penalties charge nothing extra; SWI/FIQ entry
charge a flat +4. Reference behaviour (read for definitions only): S/I/N
accounting with S=1, I=1, N=2 (datasheet profile) or N=4 (default profile),
per-class charges for loads/stores (S+N), branches, LDM/STM
((count-1)S+N+I), MUL (data-dependent). Measured consequence: ~2.025x
instruction throughput at equal cycles/frame (R8). A spec-grounded S/I/N
implementation is a testable isolated experiment (not done this round —
budget); no clock constants were changed.

## CR-R9-09 diagnostics (Lane C, committed `6410847`)

Found and fixed a real diagnostic gap: the instruction ring was silently
capped by a 64 MiB byte budget (~800k records) regardless of
`--instruction-limit`, losing pre-trigger windows (this caused the R9
allocation-window miss). Changes (CLI only, no core behaviour):
- New `trace --instruction-byte-limit <bytes>` plumbed to
  `Debugger::set_instruction_byte_limit` before `start_instruction_trace`
  (core caps at 256 MiB).
- Trace JSON summary now reports `instructions_limit` (effective) and
  `instruction_byte_limit`.

Quantified effect (218f trace, `--instruction-limit 4000000`):
- before: retained 798,915; allocator STR `pc=0001ca48` occurrences 0
- after (256 MiB budget): retained 3,195,660; occurrences 3; OpenFolio
  SWI site 1. Effective limits match the minimum(count, bytes/record).

Non-invasiveness (OBSERVED): same 218f run with default vs raised byte
budget — frames, registers, event counts all identical; only ring retention
differs. Guest-visible semantics unchanged by construction (CLI-side budget
only). Existing event/watch/write-trace machinery was reused, not duplicated.
Note (correction to an R8 interim note): MMIO event recording for CLIO
writes works (step events enabled by `Machine::start_event_trace`); an
earlier zero-count reading was a decimal/hex address mistake in analysis.

## CR-R9-06 evaluator evidence channel (Lane D)

From the evaluator spec (`docs/event-evidence-spec.md`, `policy-spec.md`):
only engine adapters (git, file-hash verification) produce observed/verified
evidence by default; `--evidence` files and `--analyzer-report` entries are
self_reported unless the policy sets `[evidence] trust_evidence_file` /
`trust_external_reports` (an explicit policy trust decision). Our frozen
policy sets neither, so R9's EvidenceRequired outcome is explained. No trust
flags were added mid-session and no evaluator code was modified; the channel
options are recorded for the Owner/supervisor policy decision next round.

## Worker record (CR-R9-08)

All workers specified/confirmed `opencode-go/iceman-contributor-free`.
Lane A/B/C/D fan-out (3 workers) all stalled after 1 turn (30+ min, huge
first-turn token burn, no artifacts): **FAILED** (task granularity/model
behaviour recorded as UNKNOWN cause beyond observed stall pattern).
Supervisor substituted all three lanes (folio search, evidence-channel
research, Lane C implementation) — recorded as supervisor work, not worker
success. Independent reviewer (separate run) completed normally.

## CR-R9-07 licenses / CR-R9-10 review

License state unchanged (`BLOCKED_LICENSE`, Owner decision pending; no
metadata added). Independent review of the full R10 range, including
diagnostic non-invasiveness claims: see PR/report.

## Quality gates

Workspace tests 590 PASS (unchanged count; no tests deleted/skipped),
fmt PASS, clippy PASS (existing warnings), libretro release PASS, ABI 25/25,
licenses FAIL (pre-existing). Diagnostics-on/off guest-state equality
verified as above (registers/events at 218f).

## Verdict

PARTIAL_CHECKPOINT: diagnostics materially improved and used (allocation
window now capturable; 4x retention); folio-name alignment partially
resolved (ours = "Operamath", OBSERVED; ref same-call UNKNOWN); root cause
still UNKNOWN, no boot fix. Next: capture ref folio registration write with
the improved ring + name-aligned OpenFolio ordinal, and run the isolated
S/I/N timing experiment.
