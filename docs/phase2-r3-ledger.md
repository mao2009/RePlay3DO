# Phase 2 Round 3 — ledger

Supervisor: `opencode-go/muse-ember-1.1` (`PI_MODEL=muse-ember-1.1`).
Workers: `openrouter/openrouter/free` on Pi (Owner-approved substitution for
the quota-exhausted Beam Contributor; no paid-model fallback used).

## Model verification (measured, not assumed)

- `pi --list-models`: `openrouter/openrouter/free` present (200K ctx, 4.1K
  max-out, thinking yes). Supervisor model present (1.0M ctx).
- OpenRouter auth: present in Pi auth store (value never printed).
- Non-interactive probes (thinking off): minimal reply OK; bash+read OK
  (`WORKER_BASH_OK`, first line of `Cargo.toml` read back). Edit capability
  proven by worker-produced diffs in worktrees A/B.
- Actual routed model behind `openrouter/free`: **UNKNOWN** — Pi's JSON
  mode did not expose a routed model id in the probe events, so none is
  claimed. Requests otherwise behaved as a free-tier model (small output
  cap; a first long-prompt probe returned "Request was aborted").

## Starting state (Phase 0, verified by fetch)

- `origin/main` = `dev/phase2-operator` = `8eaa1c3` (PR #16 merged).
- R3 base `6866593` (`phase2/r2-supervisor`, R2 ledger + the R1 one-line CPU
  counter fix) — carried forward, not discarded. Draft PR #18 (R2) open.
- Open issues: #17 (P0 Operator `0xD13D1014`), #15 (XBUS/CLIO DIPIR), #2
  (zmd-core). Open draft PRs #3,#6,#7,#9,#10,#11,#12,#13,#14,#18 (all DRAFT).
- Two commercial discs present locally (titles anonymised here); reference
  emulator 5DO 1.27.0 present; oss-3do-bios local build present (sha256
  `fe3b89f4…`, differs from the round-20 pinned `22a16ce7…` build — recorded,
  results below use this BIOS). No BIOS/ROM/disc bytes were sent to any
  worker; workers received code and anonymised register-level facts only.
- agent-evaluator-rs binary present (policy digest unchanged); agent-enforcer-rs
  binary present.

## Baseline at R3 start (`6866593`)

- `cargo test --workspace`: 545 passed, 0 failed (by result-line sum).
- Real-disc trace (local, anonymised): stops at frame **812**, PC `0x321d8`,
  r0=`0xD13D1014` (svc) — reproduces KI-035 exactly as R2 measured.
  cpu_undefined=0, fiq≈1372, cdrom_commands=107, xbus_dmas=12.
- 5DO same BIOS/disc: reaches OS shell (`Press STOP to quit.`) by frame 400.

## Worker record (honest)

| Worker | Scope | Outcome |
|---|---|---|
| A operator tooling | debugger MemoryWrite old-value | **Incomplete.** Added `old_value`+`registers` fields to `replay3do-trace` event.rs only; population in debugger.rs not done, tree did not compile. Not imported. Note: trace events already carry a full register snapshot in the envelope, so the useful remainder is pre-write old-value capture in the bus layer (follow-up). |
| B ARM CPU | empty LDM/STM (CR-P2-01/02) | **Partial, supervisor-corrected.** Produced the correct one-hunk change (`take_undefined`) but truncated `tests/arm_semantics.rs` (499 lines deleted, bogus Flat::write32). Supervisor stopped the worker, restored the test file, kept the verified hunk, added regression tests. |
| C/D/E (CLIO/MADAM/validation) | — | Not separately staffed; supervisor implemented DMA8 (C+D) and ran all boot/game verification (E) directly. |
| F independent review | read-only review of `6866593..ae10bf5` | **APPROVE**, 0 MERGE_BLOCKER (openrouter/free, edit/write excluded). F-1 (MAJOR, DMA8 dest wrap) fixed post-review; F-2 (MEDIUM, pre-change savestate DMA8_LEN=0) and F-3 (MEDIUM, ARMv3 empty-list quirk) triaged FOLLOW_UP. Re-review of the F-1 fix: supervisor-verified by new unit test. |

Concurrency: 2 workers (A+B) as instructed, both via separate worktrees
(`/tmp/replay3do-r3/{a-operator,b-cpu}`). No 429s observed from OpenRouter
free in R3 (1 aborted long probe). Worker processes were stopped by the
supervisor (process-group TERM) after B's test destruction; no orphans left.

## Operator analysis (new evidence this round)

1. **Item-table chunk writes**: write-trace of the chunk table
   (`0x26bc0..`) shows one post-init store only — frame 210, PC `0x19d80`,
   chunk0=`0x1ffc00`. Entries 1/2 are never written through frame 1000.
   The 1-chunk-vs-3-chunks divergence (R30) is an effect of blocked
   progress, not the cause.
2. **SWI silence**: OpenFolio (`0x10024`) is called at frame 215; between
   frames 220 and 812 there are **zero** SWI calls/returns. The calling
   task is in a user-mode spin at `0x284e8`:
   `ldr r0,[r13]` / `movs r0,r0,rrx` / `str r0,[r13]` / `b .` with
   `[r13]` pushed as 1 by the prologue at `0x284e0`. Only the loop itself
   writes that word; exit requires the kernel interrupt path.
3. **Interrupt handler**: FIQ handler (reads INT0 at `0x21ea8`, mask at
   `0x21eac` = `0xe0000206`) fires throughout the spin (causes
   `0x209`/`0xb`/`0x109`/`0xd`) and returns to the spin each time. XBUS
   DMA transfers do occur in-window (frame 513, to `0x41700`…).
4. **Region comparison**: the message-port/task region `0x1fd500..`
   is byte-identical between ours (frame 220) and 5DO (frame 930) except
   a few pointer/timing words — including `[0x1fd570]=0x20`. That field
   is normal state, not corruption.
5. **DMA8/INT1 hypothesis — refuted as sole cause**: guest programs
   MADAM DMA8 + `MCTL PLAYXEN` every frame from frame 213; we implemented
   the transfer + INT1 bit 0 (below). After the change the handler does
   read INT1 pending (`0x60` at `0x21f08`, value 1, as in 5DO), yet the
   same-condition trace still stops at frame 812 with `0xD13D1014`.
   First causal divergence is therefore downstream of interrupt
   dispatch that now matches — next step is a same-invocation comparison
   of the kernel FIQ handler's task-switch decision (timer bit 3 is
   pending but masked out of `0xe0000206`; scheduler tick source and the
   PrivServer wakeup signal remain unidentified).

No error-value forcing, PC forcing, OS bypass, or title-specific hack was
used anywhere.

## Product changes this round

- **`06ed749` MADAM/CLIO: DMA8 completion + INT1 bit 0.** DMA8 registers
  (`0x570/574/578`), idle length sentinel, `MCTL_PLAYXEN` trigger in the
  bus: sludge word + length bytes filled `0xFFFFFFFF` (empty-pbus model;
  pad packets remain on the existing SPORT path — follow-up), dest/
  progress advance, PLAYXEN clears, INT1 bit 0 raised, `dma8_transfers`
  stat. Semantics taken from observed guest register programming and
  reference register behaviour; implementation is original code in this
  repo's architecture. Two bus unit tests (transfer, idle-length).
- **`ae10bf5` CPU: empty LDM/STM takes undefined exception** (CR-P2-01/02;
  worker B hunk, supervisor-verified) + regression test.
- Savestate: DMA8 registers are part of the MADAM register file saved
  wholesale; INT1 pending/mask already saved. No format version change.
  (`dma8_transfers` is a runtime stat, not persisted.)

## Game milestones (local disc, anonymised)

1. Boot ROM: reached. 2. CD recognised: reached. 3. Portfolio OS loaded:
reached. 4. Operator started: partial — folio opens fail with
`0xD13D1014`. 5–10. Not reached (unchanged from R2).

## Evaluator / Enforcer

- Evaluator (policy digest `sha256:0bf9b3d4…`): honest R3 event stream
  (supervisor + worker-B implementation events, runtime + test evidence,
  no completions claimed for A, no BLOCKER_RESOLVED) → net score **0**,
  termination **Continue**, completion_allowed=false, 6/6 required tasks
  runnable. Correctly refuses to reward the refuted hypothesis.
- Enforcer (probe repo): canonical `repo.delete`/`git.push` DENY as
  expected; aliases `merge`/`push_main` still return
  `ALLOW_NOT_PROTECTED` — **upstream feedback (reproduced again)**:
  operation aliasing bypasses the protected list; also `authorize`
  without `--audit` writes no audit entry (by-design flag gate).

## Quality gates at `ae10bf5`

- `cargo fmt --all`: clean. `cargo test --workspace`: **549 passed, 0 failed** (at `0eb4cf7`).
- Independent review (worker F, openrouter/free, read-only): APPROVE, 0 CRITICAL, 0 MERGE_BLOCKER; F-1 fixed in `0eb4cf7`, F-2/F-3 FOLLOW_UP.
- `cargo clippy --workspace --all-targets`: no errors (pre-existing warnings only).
- Release build: OK. libretro ABI script: all 25 required symbols exported.
- `cargo deny check licenses`: FAILS only on first-party crates being
  unlicensed (pre-existing CR26-08, Owner MIT decision pending) — no new
  dependencies this round, no new license failures.

## Open items carried forward

- KI-035 Operator stop: narrowed (spin-wait window + handler behaviour
  characterised; DMA8/INT1 refuted as sole cause), root cause open (#17).
- CR-P2-03/04 open; CR-P2-01/02 addressed by `ae10bf5`; CR-P2-05 (READ_ID
  provenance) unchanged; CR-P2-06 partially addressed (workers ran,
  evaluator/enforcer exercised); CR-P2-07 addressed (no completion claims
  without evidence); CR-P2-08 (input connected-flag savestate audit) open.
- Worker A remainder: bus-level old-value capture for MemoryWrite events.
- DMA8 pad-packet data path (pbus FIFO content) not modelled.
- F-2: savestates written before `06ed749` restore `DMA8_LEN=0`; a guest
  that arms PLAYXEN before programming length would write one sludge
  word at the restored dest. Guests program length first (observed);
  normalise on restore if a case appears.
- F-3: guest code relying on the ARMv3 empty-LDM/STM PC+base quirk
  would now take the undefined exception. The boot trace never executes
  an empty list (cpu_undefined=0 before the change).
