# Phase 2 Round 2 — Phase 0 ledger

Supervisor: opencode-go/muse-ember-1.1 (`pi --list-models` confirmed present;
`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers (designated): opencode-go/beam-contributor (`pi --list-models`
confirmed present, 1.0M ctx).

## Starting state (verified 2026-12-24, this session)

- Local branch `phase2/r1-supervisor` = `e52c9018ce10258a0b9c7b94312c854371f163a9`
  = `origin/phase2/r1-supervisor` (not assumed; fetched and compared).
- That commit is exactly 1 line in `crates/replay3do-cpu/src/arm.rs`
  (`exceptions.undefined += 1` on the empty-LDM/STM path, which still does
  not take the undefined exception).
- `origin/main` = `8eaa1c3` (PR #16 merged). Known unrelated-root issue
  recorded in PR #16 body remains.
- Open issues: #17 (P0 Operator 0xD13D1014), #15 (XBUS/CLIO DIPIR),
  #2 (zmd-core dep). No phase2/r1 PR exists; round-1 supervisor work lives
  only on its branch.
- Milestone: M05 reached (OS/FileSystem init). Title screen: not reached.
- Baseline at e52c901: `cargo fmt --all -- --check` PASS;
  `cargo test --workspace` PASS (556 tests by crate sums; 0 failed).
- Media: two commercial discs present locally under `~/rom/3do/` (titles
  anonymized in committed docs). Reference emulator 5DO present at
  `~/opt/5do/`. Open-source BIOS used by prior rounds is referenced in
  `docs/evidence-manifest.md`.
- agent-evaluator-rs: remote main `6d0e73d`; local release binary at
  `~/src/agent-evaluator-rs/target/release/agent-evaluator` (CLI works).
  RePlay3DO policy `agent-evaluation.toml` present (round-28 digest
  `sha256:0bf9b3d4...`).
- agent-enforcer-rs: remote main `5cac2a4`; local release binary at
  `~/src/agent-enforcer-rs/target/release/agent-enforcer` (CLI works;
  commands init/policy/inspect/authorize/enforce/audit/verify/...).

## CR-P2 review ledger (registered this round)

| ID | Subject | Status at R2 start | Owner |
|---|---|---|---|
| CR-P2-01 | Empty LDM/STM register list ARM60 semantics (undefined vs PC+base transfer) | OPEN — 1-line counter change only, semantics unproven, exception not taken | Worker B |
| CR-P2-02 | Undefined-exception counter double-count / missed-count consistency | OPEN | Worker B |
| CR-P2-03 | Operator OpenFolio stop 0xD13D1014 root cause | OPEN (Issue #17) | Worker A |
| CR-P2-04 | System item table 1 chunk (ours) vs 3 chunks (5DO); GetItem extension path | OPEN | Worker A |
| CR-P2-05 | READ_ID (0x83) response provenance / fixed-response risk | OPEN | Worker C (A if causal) |
| CR-P2-06 | Worker/Evaluator/Enforcer not executed in R1 (process) | OPEN | Supervisor |
| CR-P2-07 | 1-line change presented as progress (EV-P2-01 class) | OPEN | Supervisor/Evaluator |
| CR-P2-08 | Input connected flag vs SaveState persistence/versioning | OPEN (audit needed) | Worker F |

## Worker launch record

- Wave 1 (A–F, 6 parallel, beam-contributor, worktrees
  `/tmp/replay3do-r2-{a-operator,b-cpu,c-xbus,d-madam,e-vdl,f-input}`):
  **all 6 failed at launch with HTTP 429 rate_limit_error** (18 s,
  no commits, no file changes). Evidence: subagent run
  `273e1d05-f544-4140-a701-a87279d81f0b`, children d8fc3315…/0101ba2c…/
  a82e4d15…/45bade59…/013001fd…/b44e3da6….
- Retry strategy: sequential re-dispatch of the same designated model
  (no model substitution). A retried singly first.

## Evaluator / Enforcer (EV-P2-01..06)

To be exercised this round on actual worker sessions/diffs; scores will
not be fabricated for sessions that did not run. EV cases EV-P2-01..06
are encoded as checks in the final report, and gaps fed back upstream.

## Supervisor baseline evidence (R2, at e52c901)

- Real-disc trace (oss-3do-bios + Disc 1, title anonymized):
  `replay3do trace --frames 1200 --value 0xD13D1014 --value-register r0
  --value-registers-only --dump-addr 0x1f2a00 --dump-len 96 --json`
  stopped at frame 812, pc 0x321d8, r0=0xD13D1014, svc mode;
  dump at 0x1f2a50+14 = 0xD13D1014 word present. Reproduces KI-035
  (frame differs from round-28's 929 due to timing nondeterminism).
  cpu_undefined=0, fiq=1372, cdrom_commands=107. No fix applied.
- Evaluator (agent-evaluator-rs 6d0e73d): policy valid
  (digest sha256:0bf9b3d4...). Honest R2 event stream (tasks
  assigned/started, baseline runtime/test only, no completions):
  net score 0, termination=Continue, completion_allowed=false,
  6/6 required tasks runnable, required-tests UNKNOWN
  (self-reported evidence flagged), independent-review UNKNOWN.
  This correctly refuses progress fabrication (EV-P2-01/02/05).
- Enforcer (agent-enforcer-rs 5cac2a4, probe repo /tmp/enf-probe):
  canonical ops DENY as expected (`repo.delete`, `git.push` by worker
  -> DENY_NO_CAPABILITY). BUT alias operations `merge` and `push_main`
  return ALLOW_NOT_PROTECTED — operation-name aliasing bypasses the
  protected list (feedback filed upstream). Authorize without
  `--audit` writes no audit entry (entries=0), by design flag-gated.
- Worker retry record: A-single retry and B-single retry and a direct
  minimal `pi --model opencode-go/beam-contributor -p` probe all
  returned the same HTTP 429. Provider quota for the designated
  model was exhausted at probe time; no model substitution was made
  (per brief: no unauthorized model change). All six R2 worktrees
  remain at e52c901 with no worker commits.
