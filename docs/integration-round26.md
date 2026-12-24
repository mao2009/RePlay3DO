# Round 26: A/B/C/D integration

Branch: `mao2009/r26-abcd-integration`
Integration worktree: `/home/loach/orca/workspaces/RePlay3DO/r26-integration`

## 1. Starting state (Phase 0)

Fetched `origin` and re-read every lane head; no SHA from an earlier report was
assumed current.

| Ref | SHA | Classification |
|---|---|---|
| `origin/main` | `e78b78f` | **not usable as an integration base** (see below) |
| `mao2009/r24-c-hardware` (C) | `10191b6` | INTEGRATE (chosen base; 99 commits) |
| `mao2009/r23-integrated-validation` | `e81642b` | ALREADY_INTEGRATED (ancestor of `10191b6`) |
| `mao2009/r22-c-hardware` (C) | `d7ba371` | ALREADY_INTEGRATED |
| `mao2009/r21-c-integrated-validation` (C) | `257fa3a` | INTEGRATE (8 unique commits) |
| `mao2009/r21-a-integrated-boot` (A) | `92190d8` | INTEGRATE (8 unique commits) |
| `mao2009/r20-supervisor` | `8fd6bde` | ALREADY_INTEGRATED |
| `mao2009/r20-a-privserver` (A) | `276f0fe` | ALREADY_INTEGRATED |
| `mao2009/r19-d-quality` (D) | `d486c64` | INTEGRATE (7 unique commits) |
| `mao2009/r19-b-debugger` (B) | `ef2f039` | ALREADY_INTEGRATED |
| `mao2009/bullhead` | `1a067af` | ALREADY_INTEGRATED |

`origin/main` is a single root commit (`e78b78f`, ".gitignore for Rust
project") whose tree contains only `.gitignore`. The lane branches have a
different root history. A PR from any lane to `main` therefore cannot be a
normal fast-forward/three-way merge. This round did **not** rewrite `main`;
the Owner must decide how `main` is reconciled with the lane history.

Open PRs at the start: #1, #3-#14 (all Draft). Issues: #2, #15.

## 2. Integration commits

Base `10191b6`, then:

| Commit | Content |
|---|---|
| `00a30aa` | merge D (`d486c64`) |
| `4bb890b` | merge A (`92190d8`) |
| `62e4afe` | merge C (`257fa3a`) |
| `46a3e2d` | conflict-resolution follow-up (SWI frame model, session counters) |

## 3. Conflicts and resolutions

Conflicts were resolved by comparing behaviour, tests and the later lane
history; neither side was discarded mechanically.

| File(s) | Merge | Decision |
|---|---|---|
| `core/src/machine.rs`, `core/src/savestate.rs` | D | Kept both test sets. The round-23 B frame model is the newer one; D's header/Miri and media-root tests were added. |
| `docs/license-audit.md`, `docs/progress.md` | D | Kept both sections (D's analyzer pin and round-20 evidence appended to the current text). |
| `core/src/debugger.rs`, `docs/*` | A | Kept the round-23 B task-aware SWI pairing and session-boundary model. A's session-boundary intent was preserved by resetting session-scoped counters and the module-entry cursor in `start_event_trace`. |
| `clio/src/lib.rs`, `core/src/cdrom.rs`, `dsp/src/lib.rs` | C | Kept the round-24 C refinements (`10191b6`, `d7ba371`): C's round-21 code is SUPERSEDED by its own later commits. |
| `core/src/debugger.rs` | C | Kept B's frame model; C's round-21 debugger counter patch is superseded. |

Three merged tests encoded older expectations and were updated to the
integrated model with an explanatory comment (not deleted or skipped):
`a_new_trace_session_resets_session_counters` (A; the unmatched return is
now reported explicitly), `out_of_order_swi_return_pairs_by_index_and_keeps_other_frames`
and `swi_return_is_not_paired_across_a_task_switch` (C round 21; the round-23 B
model pairs by index and keeps the other frames instead of discarding them).
The independent review noted the mismatch between "two" and the three
annotated tests; this paragraph is the correction.

## 4. Verification

| Gate | Result |
|---|---|
| `cargo fmt --all -- --check` | pass |
| `cargo check --workspace` | pass |
| `cargo clippy --workspace --all-targets` | pass (warnings only, all pre-existing) |
| `cargo test --workspace` | **542 passed, 0 failed** at `e01cf73` (540 before the v6 change); `replay3do-core` 203 passed after the review fixes |
| `cargo build --release -p replay3do-cli` | pass |
| `cargo deny check` | advisories/bans/sources ok; **licenses FAILED** (first-party crates, unchanged; `MIT_ADOPTION_PENDING_LEGAL_REVIEW`) |
| MCP smoke | `initialize` + `tools/list` over stdio returned valid JSON-RPC results |

Previous lane results (e.g. 527 PASS) were not reused.

## 5. Real-game boot evidence (Psychic Detective Disc 1)

Environment: oss-3do-bios 1 MiB (`/home/loach/work/bios-artifacts/oss-3do-bios.bin`),
Psychic Detective (USA) Disc 1, no audio changes.

### 5.1 5DO 1.27.0 reference

`5DO` reaches the OS shell and prints `Press STOP to quit.` by **frame 220**.
`operamath`, `graphics`, `audio` and `eventbroker` are all started.
This is the normal path for the same BIOS and disc. It also reaches the shell
within 500 frames with `--cd-speed 2x` and `--cd-speed 1x`, so CD pacing alone
does not explain the RePlay3DO failure.

### 5.2 RePlay3DO at the integration head

- `Filesystem startup completed.` is reached.
- `OpenFolio` (SWI `0x10024`) is called; the module-load SWI `0x10025` at
  FileSystem PC `0x3fa24` (trace id 157) never returns.
- The kernel idles at `0x284e8`; FIQ causes `0xb`/`0x209` alternate each frame.
- `oper: couldn't open 'Operamath' folio, err -784527340` (`0xD13D1014`)
  for Operamath, graphics, audio; no shell task.

### 5.3 First instruction-level divergence

A prefix comparison of the instruction traces from reset (5DO:
`--frames 0 --trace-frames 5`; RePlay3DO: `--frames 5 --instructions`) shows
**61,271 identical instructions**, then:

| | PC | Next PC |
|---|---|---|
| 5DO | `0x3003ee0` | `0x3003ec0` (VCNT did not wrap) |
| RePlay3DO | `0x3003ee0` | `0x3003ee4` (VCNT wrapped) |

The code polls CLIO `VCNT` (`0x3400034`) and compares it with the previous
value. This is a sub-line video-timing difference at the wrap boundary, not
yet proven to cause the folio failure.

### 5.4 Failing dispatch

At the integration head, `0x32824: blne 0x32384` is taken because bit 4 of
`r1` is set. `0x32384` reads `[r0+0x10e]`; for the stack object at
`0x1fd5f0` that byte is 0, so the jump table falls through to `0x32440`,
which stores the literal `0xD13D1014` (at `0x32250`). In 5DO the same
instruction is reached with `r1=0xE3` and the branch is **not** taken, so the
error path is never entered. The object type byte is 0 in both emulators, so
the difference is the `r1` value (branch condition), not the object.

This narrows the failure but does not yet prove the root cause. It is recorded
as evidence, not as a fix.

## 6. Remaining backlog

- Root cause of the `r1` difference before `0x32824` (task/message state).
- VCNT timing model at the wrap boundary.
- SaveState v6 contract (CD pacing phase, DMA progress, interrupt/FIQ state):
  contract written in `docs/savestate-v6.md`; CD pacing phase is persisted
  (`STATE_VERSION = 6`), the AudioFIQ latch stays runtime-only and is not persisted.
- `main` history reconciliation (Owner decision).
- Performance regression versus `8fd6bde` (kept as backlog; not a merge
  blocker for this round).
- Independent review of this integration delta.

## 7. Resume

```sh
cd /home/loach/orca/workspaces/RePlay3DO/r26-integration
cargo test --workspace
./target/release/replay3do run \
  --bios /home/loach/work/bios-artifacts/oss-3do-bios.bin \
  --disc "/home/loach/rom/3do/Psychic Detective/Psychic Detective (USA) (Disc 1).cue" \
  --frames 1000 --json
```

5DO reference:

```sh
/home/loach/opt/5do/FiveDo.Cli run \
  "/home/loach/rom/3do/Psychic Detective/Psychic Detective (USA) (Disc 1).cue" \
  --bios /home/loach/work/bios-artifacts/oss-3do-bios.bin \
  --frames 250 --kprint /tmp/5do-kprint.txt
```
