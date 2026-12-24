# Development Progress

Updated: 2026-12-23 (round 22 C checkpoint replayed on the round-23 B base)

## Round 22 C hardware checkpoint

Branch `mao2009/r22-c-hardware`, started from the common integration base #14 `e81642b` (A+B+C+D, round 23 B) per O-22C-02, then the C commits were replayed: `c518732` (CD pacing + AudioFIQ), `8504d84` (CD/DSP comments and the two-sector DMA boundary test), `5dbd964` (paced request-id test).

| Item | Result |
|---|---|
| Cherry-pick conflicts | `cdrom.rs` fields were merged keeping B's request/media generation fields and the C pacing fields. The `5773f28` debugger counter patch was dropped: B's round-23 SWI pairing is task-aware and supersedes the older return-address heuristic. Other C changes were kept. |
| CD pacing | Same model as round 21: 83,333 cycles/sector at 2x, first sector immediate, one buffered sector, pacing phase `serde(skip)`. |
| Pacing persistence | Not persisted. SaveState is v5 on this base; adding fields needs a v6 decision by the integration Supervisor. A restored state deterministically restarts the phase (first sector immediate). |
| 24-bit READ count | Still not adopted. The round-21 deadlock evidence stands. |
| AudioFIQ | DSP INT write (0x3EE) -> CLIO INT0 bit 11, one request at a time. |
| Performance | Controlled 600-frame runs (same host/BIOS/disc/release/no-audio): `8fd6bde` 356-378 fps, `e81642b` 158-161 fps, this branch 169-174 fps. The 2.1-2.3x regression is in the merged A/B/D analysis path, not CD pacing. `perf` is blocked by `perf_event_paranoid`; debugger-inactivity and frame-boundary micro-optimizations were measured, did not recover the time, and were discarded. RSS 10.0-10.8 MB. |
| Operator | No progress: the Operamath entry runs, SWI `0x10025` still completes via a task switch, `0xD13D1014` remains. No game boot claim. |
| Tests | `cargo test --workspace`: 525 passed, 0 failed. |
| Independent review | Delta `e81642b..e32c605`: MERGE_BLOCKER 0, P2 x5. Fixed after review: `has_data` keeps physical semantics while the poll view stays READ-only; pacing no longer banks credit after idle; AudioFIQ mask/coalescing/zero-write tests were added. Unverified: the reference's zero-write semantics (reference source not in the worktree) and the DSP-program store path. |
| Status | Condition D `PARTIAL / CHECKPOINT`; no external blocker. |


## Round 23 B results

Start `0e34f34`; B HEAD at the end of this round is on
`mao2009/r19-b-debugger`. A/B/C/D were integrated on
`mao2009/r23-integrated-validation` (Draft PR #14). Subagents were still not
callable in the working request, so the lanes ran sequentially in one agent;
no independent review is claimed.

| Item | Result |
|---|---|
| CR22B-01 save-state v5 | Frame progress is validated with checked arithmetic: `start <= cpu.cycles`, `1 <= target-start <= CYCLES_PER_FRAME`, CPU at most one instruction past the target, instruction cap. Invalid states are rejected before any machine mutation (tested). |
| CR22B-02 reset anchor | The frame clock is now one anchor serviced by every execution API. A reset restarts the anchor; the pre-reset progress is not reused. |
| CR22B-03 API time | `run_frame`, `run_cycles`, `step_instruction`, debugger step and libretro all go through the same boundary service, so `end_frame` runs exactly once per frame and crossing several frames with `run_cycles` completes each one. A halted CPU completes no frame (`FrameResult.halted`). |
| CR22B-04 non-LIFO SWI | A matching frame is removed by index; other tasks' frames are kept. Task/session identity hooks, explicit task termination, capacity accounting. |
| CR22B-05 classification | PC/mode-only matches are `context_unverified`, never `EXACT_MATCH`. Real-ROM measurement: 158 frames created, 153 context-unverified, 24 unmatched returns, 0 exact, 0 task mismatch (no task identity available). |
| CR22B-06 v4/v5 | v5 state from `0e34f34` loads with identical registers. v4 is explicitly rejected: the CD layout changed after v4 and postcard has no field boundaries, so it cannot be mapped safely (documented). |
| CR22B-07 CD completion | `ReadComplete` is renamed `fifo_drained` and documented as drive-side FIFO completion, not OS I/O completion. |
| CR22B-08 request IDs | IDs and generations are serialized in the CD device; `last_interrupt_cause` is resynchronized after restore. Debugger/trace state is not saved and starts a new session. |
| CR22B-09 SWI stats | Frame counters (created/completed/discarded/pending) and return counters (exact/context_unverified/ambiguous/unmatched/task_mismatch) are separate, with discard reasons. |
| CR22B-10 memory | Retained-byte budgets remain logical limits, not an RSS cap; RSS was not re-measured this round. |
| CR22B-11..13 docs | `trace-api.md` corrected for v5/v4, event and classification updates; this section; `docs/rom-verification-manifest.md` records the evidence manifest. |
| A/B/C/D integration | `mao2009/r23-integrated-validation` merges A (`276f0fe`), C (`9e5a573`, `8fd6bde`) and D (`53c799b`) onto B. Conflicts: `debugger.rs` (B model kept, A session-boundary adopted), `docs/progress.md`, `docs/license-audit.md` (C sections kept). `cargo test --workspace`: 517 passed, 0 failed. |
| Operator | Not fixed. New device-level evidence shows the CD drive completed every READ (request 107 at frame 630, requests 113/114 at frame 930). The 300-frame gap is guest-side processing, not a stalled transfer. The `0x40000000` busy flag in `[r6+0x58]` is set/cleared by the OS. Root cause of the Operator folio failure is still not proven. |
| Tests | B: 505+ passed (see the final report); integrated: 517 passed. |
| Independent review | Not performed in this request. |

Updated: 2026-12-23 (round 23 B)

## Round 22 B results

Branch `mao2009/r19-b-debugger`, start `02b779f`. Subagents were still unavailable
in the working request (the tool only appears on a later request), so the lanes ran
sequentially in one agent. No independent review is claimed.

| Item | Result |
|---|---|
| CR21B-01 partial-frame save | `frame_progress` is part of save state v5. Version-4 states are still read and restored at a frame boundary (logged, not silent). Invalid progress is rejected. Mid-frame save/restore, repeated save/restore and mixed APIs are deterministic against a plain run. |
| CR21B-02 module overlap | A same-base replacement is validated against every *other* region before the atomic swap; a rejected replacement keeps the old module. Tests cover expand/shrink, neighbour overlap, boundaries, order, overflow and invalid entries. Passive RAM overwrite is not claimed to be detected. |
| CR21B-03 CD request IDs | Packet, accepted, READ, completion IDs are separate; the active READ keeps its ID across later commands. Interrupt/reset/media generations are recorded. |
| CR21B-05 CD interrupts | Interrupt events are emitted only on a cause change or a delivery, with the cause bits; unchanged level checks produce nothing. Poll-mask changes are events. |
| CR21B-06 CD units | Sector count, sector size (2048), queued bytes, remaining sectors and LBA are separate fields in the device event, the rich trace and the portable projection. |
| CR21B-04 A/B SWI | Common frame model: task identity hook (Portfolio-specific discovery stays outside the emulator), session id, non-LIFO matching, superseded-frame discard, and `EXACT_MATCH`/`AMBIGUOUS`/`UNMATCHED`/`DISCARDED`/`SESSION_BOUNDARY` counters. A-lane PR #10 was not merged, so its CR20A findings are not claimed as integrated. |
| CR21B-07 module entry | `module_entry` (reached) and `module_entry_executed` (retired) are separate. Real-ROM operamath: reached twice, executed twice, executed event once, `entry_executed=true`; the AIF branch target, RAM region and executed PC agree. |
| CR21B-08 TraceBuffer | `drain()` now moves the events out, so a forgotten iterator cannot corrupt accounting. Tests include `mem::forget`, partial drain, clear/shrink/push and byte budgets. |
| CR21B-09 execution APIs | Documented contract: only `run_frame` owns frame progress and `end_frame`; `run_cycles`/`step_instruction` never complete a frame. Mixed use is tested not to double count. |
| SWI re-measurement | 158 calls, 152 paired, 23 ambiguous returns, 2 unmatched, 5 superseded frames, 1 frame left open, 0 task mismatches (no task identity supplied). |
| Operator | Not fixed. No guest-visible emulation path was changed in this round, so the previously recorded `0xD13D1014` busy-flag evidence stands; it was not re-acquired at this HEAD. |
| A/B/C/D integration | Not performed (branches not merged; no approved integration). |
| Tests | `cargo test --workspace`: see the final report. |

Updated: 2026-12-23 (round 22 B)
Updated: 2026-12-23 (round 21 A integration)

## Round 21 A results (all-lane integration, PARTIAL / CHECKPOINT)

Integration branch `mao2009/r21-a-integrated-boot`, created from the latest
round 19/20 B head (`02b779f`) and merged with A (`276f0fe`), C (`9e5a573`) and
D (`c7125c3`) in that order; each lane is based on `5ad981a`. Integration is
not an official merge and no lane branch was modified.

| Item | Result |
|---|---|
| A/B convergence (CR20A-01) | Kept B's frame model (frame id, depth, caller mode, call/return PC, LR, CPSR/SPSR, EXACT pairing by mode+PC, `AMBIGUOUS`/`DISCARDED` classification) over A's return-PC-only pairing. |
| Session boundary (CR20A-05) | Added on top: `start_event_trace` discards pending frames (counted in `swi_frames_discarded`) and resets the module entry cursor. Regression test `a_new_trace_session_discards_pending_swi_frames`. |
| SWI measurement at the integration head | 3000 frames: 337 calls, 309 paired returns, 28 discarded (all `mismatched_return`), 0 unmatched. |
| CR20A-03 evidence | Round 21 A section in `docs/evidence-manifest.md` with the integration head, binary hash, trace settings and artifact hashes. |
| CR20A-04 | B's bounded frame stack plus `swi_discarded` events and discard counters; no silent drop remains in the SWI path. |
| CR20A-06/07 | A's tests are named for what they prove; the same-PC cross-task limit stays documented as `AMBIGUOUS`, not as general correctness. |
| Operator / PrivServer | Not resolved. At the integration head the Operamath `OpenFolio` still blocks and returns `0xD13D1014`; the PrivServer item identity remains undecoded (KI-039). |
| Tests | `cargo test --workspace`: 494 passed, 0 failed. |
| Review follow-up (R21A-01) | A save-state restore now discards open SWI frames like a reset (`discard_swi_frames`, shared by reset/restore; session start separately resets the per-session counters and cursor) with a machine-level regression test. |
| Review follow-up (R21A-02) | The evidence manifest distinguishes the measurement commit from later documentation/debugger-bookkeeping commits. |
| Game boot | Not reached; no title-screen claim. |

## Round 21 B results

Branch `mao2009/r19-b-debugger`, start `c6d5fda`. Subagents were still unavailable in
the working request (the tool only appears on a later request), so the lanes ran
sequentially in one agent; this is recorded, not reported as parallel work.

| Item | Result |
|---|---|
| CR20B-01 stepping | Observation (module entry, value watches) is separated from stopping. Breakpoints are checked while stepping, with a one-shot ignore for the breakpoint a step starts on. Priority is documented: step budget > breakpoint > value watch. Tests cover 0/1/many steps, module observation, value watch and budget preservation. |
| CR20B-02 frame timing | A debugger stop keeps `(start, target, instructions)`; resuming continues the same frame budget. `end_frame` runs exactly once. A reset restarts the budget. Save states are unchanged and start a new frame on load. A stop/resume run is bit-identical to a normal run (registers, RAM, cycles, instructions, frames, VCNT, CD stats). |
| CR20B-03 memory budget | `TraceBuffer::drain` resets `retained_bytes` (full, partial and dropped iterators); tests cover drain/push/clear/shrink/limit/oversized. Instruction records get their own byte budget. Event and instruction budgets are logical retained bytes; RSS is reported separately. |
| CR20B-04 module lifecycle | Modules have ids and generations, replace on the same base, reject overlaps, can be unloaded, and are cleared with `module_unload` events on reset and state restore. `verified` distinguishes DMA-loaded/registered from passive scans. |
| CR20B-05 CD semantics | `CdEvent` is recorded at device points (command byte, packet complete, accepted, read begin, sector ready, read error, interrupt, reset, disc change) with a request id, then exported as `cd_trace`. Raw MMIO events remain separate; the old MMIO-to-command synthesis was removed. |
| CR20B-06 instruction trace | `last_insn_valid` prevents a stale instruction word from being paired with a new PC after IRQ/FIQ delivery. SWI discards are classified (`retry`, `context_switch`, `mismatched_return`). |
| CR20B-07 frame counts | Only completed frames increment the frame count; the GUI no longer counts a paused frame, and CLI reports attempts versus completed frames. |
| CR20B-08/10/11 file parsing | `disasm`/`aif` read only the requested range with `seek`/`read_exact`, `--offset` is separate from `--address`, and invalid counts are errors instead of a silent default. |
| CR20B-09 reset events | Reset events carry `synthetic: true`; the CD reset is also reported by the device itself (`cd_trace`). The machine reset is one synchronous operation whose per-scope events are derived. |
| SWI re-verification | 158 calls, 146 paired returns, 12 discarded, all `mismatched_return` (no retry or context-switch cases in this run), 0 unmatched. |
| 61,274 match | Re-verified at the new HEAD with the typed diff (PARTIAL_MATCH because 5DO has no per-instruction registers). |
| operamath | Registered as a verified DMA module (base `0x36500`, entry `0x38230`); `module_entry` fires twice at frame 337. The entry is the AIF branch target and disassembles as valid ARM code. |
| Operator `0xD13D1014` | Re-confirmed at the new HEAD: r0 at `0x321d8`, frame 929, `[r6+0x58]=0x40000000`, `[r6+0x5c]=0xD13D1014`. The busy bit is set at frame 629 and cleared at 930. Root cause not proven or fixed. |
| Tests | `cargo test --workspace`: 487 passed, 0 failed (476 baseline + 11). |
| Independent review | Not performed in this request. |

Updated: 2026-12-23 (round 21 B)

## Round 20 B results

Branch `mao2009/r19-b-debugger`, start `2057d27` (round 19 B). The round
hardens the analysis platform, then uses it on the Operator failure.

| Item | Result |
|---|---|
| CR19B-01 I/O errors | `diff_readers` returns a typed `DiffError` (`Io`, `LineTooLong`, `InvalidUtf8`, `InvalidOptions`); EOF is distinct; the CLI prints `INPUT_ERROR` JSON and exits non-zero. Tests cover start/mid-stream/one-sided failures, invalid UTF-8, truncated traces and normal EOF. |
| CR19B-02 typed fields | `CanonicalValue` (integer, float, string, boolean, null, array, object) replaces numeric flattening. Mode, exception, module name, media, CD state, flags and event attributes are compared. Numeric strings normalize only for the portable `address` and `registers` fields. |
| CR19B-03 match classes | `MatchStatus` (`STRICT_MATCH`, `PARTIAL_MATCH`, `DIVERGED`, `UNCOMPARABLE`, `INCOMPLETE`, `INPUT_ERROR`), `--strict` versus heterogeneous mode, and counters for comparable/one-sided fields, missing records and unparsable lines. 5DO lines without registers are partial, never strict. |
| CR19B-04 SWI frames | Frames carry id, depth, caller mode, call/return PC, LR, CPSR/SPSR. A return pairs only when caller mode and return address match; IRQ/FIQ returns never pop; mismatches and resets are reported as `swi_discarded`. Re-verification of the previously reported 158 pairs: 158 calls, **146 strict pairs, 12 discarded as ambiguous, 0 unmatched**. The old 158/158 claim was wrong. |
| CR19B-05 AIF scan | Checked arithmetic, DRAM bounds, word alignment, max scan count, full-header window, structural validation, overlap and duplicate rejection. u32::MAX, huge length, truncated header and overlap tests added. |
| CR19B-06 disassembly | Whole-range validation in the core API (alignment, 32-bit overflow, address-space limit, 1..=256 count) and the same checks in CLI and MCP. `peek8` is side-effect free; a test disassembles the CD MMIO window and verifies FIFO/interrupt state is unchanged. |
| CR19B-07 memory budget | Event ring now has a retained-byte budget (default 64 MiB, max 256 MiB), per-event size cap, peak/drop accounting, shrink-on-limit-reduce, SWI/module/breakpoint/watchpoint/value-watch caps and an MCP reply byte cap. |
| CR19B-08 huge input | 1 MiB line limit, bounded window/context/divergences, string truncation (4096 bytes), serde JSON depth limit and streaming reads. |
| CR19B-09 MCP side effects | Observation contract documented: always-available tools are read-only (a test compares registers, cycles, RAM digest and trace state before/after); `debugger_scan_modules` is debug-only because it mutates debugger state. |
| New events | `reset` (begin/machine/cpu/cd/xbus/complete with cause), `disc`, `nvram` (access plus checksum-only persistence), `cd_status`, `xbus_select`, `timer`, `swi_discarded`, `memory_write` write-trace. |
| Module entry (product fix) | Round 19 B reported operamath as loaded but never entered. The region check used the +0x14 image size, which does not cover the entry point (observed operamath: base `0x36500`, size `0x1390`, entry `0x38230`). After the fix the module is registered and **module_entry fires at frame 337**. The earlier "never entered" conclusion was a detection bug, not emulation evidence. |
| Operator `0xD13D1014` origin | It is a literal at `0x32250`, loaded at `0x321d4` and stored to `[r6+0x5c]` when `[r6+0x58] & 0x40000000` is set. That bit is set at `0x32258` (frame 629) and cleared at frame 930; CD activity resumes at 930. The CD read at frame 630 (MSF `00:06:07`, 3 sectors) completed, then no CD command ran for 300 frames. This is an evidence chain, not yet a proven root cause. |
| CD wait divergence | The `cmp r3,#0x108` difference is a VCNT phase difference. `0x108` is reachable through the half-frame bit (`0x800`) in both models; 5DO sampled `0x108`, RePlay3DO sampled `0` after a wrap. No product bug is claimed from this alone. |
| 61,274 match | Re-verified with the new diff: 61,274 PC matches over ten frames, first divergence still the CD/VCNT wait path. |
| Tests | `cargo test --workspace`: 476 passed, 0 failed (437 baseline + 39 new). |
| Independent review | Not performed: the subagent tool was enabled but is only available on a later request in this session. Not reported as done. |
| Game boot | Not reached. Operator still fails; no GAMEPLAY_VERIFIED claim. |

Updated: 2026-12-23 (round 20 B)

## Round 19 B results

Branch `mao2009/r19-b-debugger`, base `5ad981a`. The round builds an analysis
platform for AI and human use; its first application is the Operator folio
startup failure.

| Item | Result |
|---|---|
| Structured event tracer | `replay3do-trace` plus `core::debugger`. Events carry kind, PC, instruction count, cycle, register snapshot, related address, BIOS CRC32 and media label. SWI call/return are paired; IRQ/FIQ carry the CLIO pending cause; MMIO, DMA, CD commands and module load/entry are recorded. |
| Differential trace | Streaming alignment by PC/event key with a bounded look-ahead window, address/PC range filters, event filters, register comparison, changed/uncomparable field lists, first-divergence context and JSON report. No whole-file buffering. |
| Operator support | Breakpoints (register/memory/mode conditions), memory watchpoints with optional value, exact value watches in registers and memory writes, AIF header parsing and module entry detection, PC reach, and SWI return-value capture. OS-specific interpretation stays in the workflow, not the emulator. |
| CPU debugger | pause/resume, bounded step, conditional breakpoints, watchpoints, registers, banked registers, memory map, disassembly, exception stop. |
| MCP | `debugger_*` tools; controls are debug-mode only, observation is always available; queries are bounded to 1000 events and 256 instructions. |
| Safety | Tracing is off by default; every buffer is bounded; a traced and watchpointed machine is bit-identical to an untraced one after the same run (tested). |
| Tests | `cargo test --workspace`: 437 passed, 0 failed (384 baseline + 53 new). |
| Real ROM use | oss-3do-bios (`72caebf`, sha256 `22a16ce7...`) with Psychic Detective Disc 1, compared against 5DO 1.27.0. See `docs/debugging.md` for the aggregate results: 61,274 instructions matched by PC over ten frames, first control-flow divergence in the CD wait path (`cmp r3,#0x108`), operamath loaded at `0x36500` but never entered, and one SWI return of `0xD13D1019` from PC `0x2c588` at frame 330. |
| Session A handoff | P0 committed and pushed on `mao2009/r19-b-debugger`; see the final report for the fixed SHA. |
| Unfinished | Timing differences make frame boundaries differ from 5DO; 5DO instruction traces carry no per-instruction registers, so register comparison is limited to RePlay3DO-to-RePlay3DO traces. The root cause of the Operator failure is not claimed. |

Updated: 2026-12-23 (round 19 B)
Updated: 2026-12-23 (round 20 A)

## Round 20 A snapshot (superseded)

The in-disc 3DO OS boots through FileSystem startup (M01-M05), but the Operator
cannot start the private folios (Operamath/graphics/audio) or the shell. The
current integration work is on `mao2009/r21-a-integrated-boot` (lanes A/B/C/D);
`mao2009/r20-a-privserver` holds the round-20 A evidence. No title screen is
reached.

## Round 20 A results (PrivServer / game boot, PARTIAL / CHECKPOINT)

Round 20 A starts from `2057d27` (round 19 B integrated; common base
`5ad981a`) on `mao2009/r20-a-privserver`. Baseline with the analysis platform:
437 tests pass. The pinned BIOS is `oss-3do-bios` `72caebf`
(sha256 `22a16ce7...`) with Psychic Detective Disc 1.

| Item | Result |
|---|---|
| Analyzer fix (product) | `swi_return` was paired by order with the next supervisor exception return, which is wrong whenever the kernel switches tasks inside a SWI: observed returns were reported at non-return PCs (`0x34488`, `0x33e28`). The pending frame now carries the SWI return address and a return is emitted only for the matching PC. Regression tests: `swi_return_is_not_paired_across_a_task_switch` and `a_new_trace_session_drops_pending_swi_frames`. 439 tests pass. |
| R19A-01 (5DO evaluation) | Corrected: 5DO never executes the module code at `0x40F00`/`0x40F40`/`0x4a96c`/`0x41000`, so its module banners are not produced there (HLE is likely, not proven). 5DO is still usable for CD/XBUS and instruction-level comparisons, but not for private-folio startup. |
| R19A-02 (PrivServer port) | **Unverified.** The cached value at `0x26bb4` is `0x1b`, but the item table, object type, port name, owner task and queue state were not decoded, so it is not claimed to be a valid port. |
| R19A-03 (terminology) | `FIRST_OBSERVED_FAILURE` = `OpenFolio("Operamath")` returning `0xD13D1014`. `FIRST_BEHAVIORAL_DIVERGENCE` is not claimed: there is no reliable reference for real OS module startup. |
| R19A-04 (module execution) | PRIVFOLIO AIF headers are parsed by the tracer (operamath entry offset `0x1D30`, graphics `0x6BBC`, audio `0x9A6C`). Operamath is DMA-loaded at `0x36500` at frame 337, graphics at `0x364e0` at 930 and shell at `0x364d0` at 2130. The `0x40000+` area is reused (frame 600: a branch table at `0x40F00`; frame 3000: the audio AIF header), so the round-19 statement that no module code runs is superseded: module code does run in the `0x3xxxx` staging area. Whether the relocated entry runs is still unproven. |
| R19A-05 (error path) | `OpenFolio` (SWI `0x10024`, caller `0x34580`) is called at frame 332 and returns `0xD13D1014` at frame 929 (597 frames). At `0x25abc` the send result is `0xD13D1014` in `r7`; the first send returned `0xD556F101` (the retry sentinel in `r12`), then the NonPrivServer retry returned `0xD13D1014`. The value is written to `0x1F2A5C` by `STR r2,[r1,#0x5c]!` at PC `0x32440` (frame 629), from the literal at `0x32250` loaded in the state switch at `0x32384`. The official meaning of `0xD13D1014` is **not confirmed**. |
| Timing test | Rebuilding with `ROM_FETCH_CYCLES` 4 instead of the provisional 17 reproduced the same folio failures (147 sectors read), so this failure is not a timing race in that parameter. The constant was restored to 17. |
| IRQ 0 | Not treated as a defect: the reference (Opera) also has no separate CLIO IRQ output; INT1 is summarised into FIQ. |
| Milestones | Reached: M01-M05 (BIOS boot, CD access, OS loaded, OS handoff, filesystem ready). Not reached: M06 PRIVSERVER_READY and later. |
| R19A-06 (evidence) | See `docs/evidence-manifest.md` (source commit, BIOS/disc/binary hashes, commands, artifact hashes, reproduction). No BIOS, ROM or RAM dump is added to the repository. |
| R19A-07/08 (documentation) | `Current phase` is updated and the old KI-035 statements are explicitly superseded in `KNOWN_ISSUES.md`; the historical round text is kept for the record. |

## Round 20 results (multi-track TOC, boot investigation)

Round 20 starts from `9e5a573` on `mao2009/r20-supervisor`.

| Item | Result |
|---|---|
| `0x8C` READ_TOC | Request byte 2 is a track selector (`0xAA` = lead-out). Implemented track selection, the lead-out entry (last track control) and the two-byte tagged error for invalid tracks. 5DO with a synthetic two-track CUE answered track 2 with `8C 00 10 02 00 47 0C 34 00 E3`. |
| Multi-track tests | Synthetic multi-file CUE (data + 2 audio tracks) covers first/last track, per-track CDCTL, nonzero start LBA, lead-out and `0xAA`; a disc-change test covers geometry replacement. |
| MSF boundaries | Tests for the 99:59:74 saturation, its inverse and the error range. |
| 5DO ~300-sector difference | Explained: 5DO reports the ISO volume size (320000 sectors) in `0x8B`; the reference `disc_data` reports the TOC lead-out (320302). No value was subtracted. |
| READ count | The reference reads a 24-bit count; adopting it regressed the Boot ROM label read because the data path is unpaced. Reverted and recorded as open work. |
| CLIO `0x308` | Read mirror of `0x304` implemented and tested. |
| Operator folio | Still failing (`0xD13D1014`). Module registry empty, module header never read by the kernel. Root cause open; ARM exception paths reviewed with no defect found. |
| Agents | 2 parallel investigations (max 2); 1 launch failure (deprecated model), 1 completed; 1 delegate completed. |
| Tests | `cargo test --workspace`: 393 passed, 0 failed. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.11. |

## Round 19 C results (provenance reimplementation)

Round 19 C starts from `5ad981a` on `mao2009/r19-c-provenance`. This is the
first round since round 15 to replace product code for a provenance item.

| Item | Result |
|---|---|
| CD `0x8B` disc info | The fixed `[0,1,1,0x47,0x0C,0x34]` payload is replaced by values from the inserted disc's TOC: first/last track and lead-out in absolute MSF (`lba_to_msf`, LBA + 150). The old MSF was exactly Psychic Detective Disc 1's lead-out, not a drive constant. |
| CD `0x8C` TOC | The fixed track-1 entry is replaced by the first TOC entry from the media: `CDCTL` (0x14 data / 0x10 audio), track number and start MSF. |
| Evidence | The reference core's runtime save states (`~/opera-verify/**/*.state`) store `disc_data`: Disc 1 `71:12:52` (lead-out 320302), Disc 2 `68:22:02`, Disc 3 `70:38:42`; `msf_current` is always `current_sector + 150`, and the track-1 TOC entry is `[0,0x14,1,0,0,2,0,0]`. |
| Independence limit | Same agent did the investigation and implementation; the evidence is reference runtime data, not hardware documentation. Not a certified clean-room implementation. |
| Tests | `cargo test --workspace`: 388 passed, 0 failed (4 new tests). Save-state format is unchanged (no new state fields). |
| Not done | No disc image is available on this host in this session, so real-ROM boot regression was not measured. `0x8D`, `0x83`, `0x82`, the READ_ID persona, the DSP encodings, the ROM wait figure and the MADAM table remain unresolved. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.10. |

## Round 21 results (D lane)

Round 21 continues from `4a9c040`; the analyzer is pinned at `b8ee92c`.

| ID | Verdict | Evidence |
|---|---|---|
| R20D-01 build manifest tampering | **FIXED (local consistency)** | `manifest_field_problems` re-checks profile vs stamp, artifact size/hash, tree, command, features/offline and forbids a reproducible-build claim; `--self-test` mutates each field. Hash equality still does not prove a trusted builder: no signed attestation exists. |
| R20D-02 JSON duplicate keys | **FIXED (gate)** | `object_pairs_hook` rejects duplicates at any depth; tests for top-level, nested and severity duplicates. Rust `serde_json` keeps the last value; it is not a trust boundary and the gate re-validates. |
| R20D-03 MCP save_state TOCTOU | **PARTIAL** | Path-based temp file + atomic rename; parent-directory swap remains. Documented, not claimed fixed. |
| R20D-04 MCP load_game TOCTOU | **PARTIAL** | Media opens are path based with `allowed_root`; `load_state` is descriptor-verified on Linux. Remaining window documented. |
| R20D-05 SaveState v5 B/C consistency | **BLOCKED on integration** | The D base has SaveState v4. v5, frame anchors and CD request id belong to B/C HEADs; compatibility must be settled by the integration Supervisor with real binaries. D's restore-atomicity contract is documented in the handoff. |
| R20D-06 ZMD multi-media restore | **PARTIAL** | Selection semantics and failure atomicity are tested; a ZMD multi-media restore test still needs a public/ test-only ZMD writer upstream. |
| R20D-07 identity-duplicate diff | **FIXED** | Exact fingerprints are matched first and each entry is consumed once; multiple entries per identity are no longer collapsed. |
| R20D-08 report schema version | **FIXED (policy)** | `docs/schema-policy.md` defines report schema, fingerprint and baseline versions, compatibility, migration and rejection. Report schema stays 1 with the documented rationale. |
| R20D-09 oversize file truncation | **FIXED** | MCP reads `limit + 1` and rejects oversize input; the core reader already rejected it. |
| R20D-10 CI trust boundary | **PARTIAL / classified** | The failing job's trusted-base `check` exits 1 (findings), which the job treats as failure. It is not a permission bug; no approval gate was removed. Owner must decide between a baseline/diff policy, accepting exit 1, or bootstrap approval. |
| R20D-11 Miri small tests | **PARTIAL** | A header-only save-state test passes under Miri (0.22 s); the full suite remains impractical (2 MiB RAM + postcard). |
| R20D-12 latest D integration | **PARTIAL** | `docs/handoff-d-lane.md` records HEADs, conflicts, compatibility conditions and required tests. Integration with PR #12/#13/#14 is the next Supervisor's task. |

## Round 20 results (D lane)

Round 20 continues from `53c799b` on `mao2009/r19-d-quality` (analyzer pinned at
`a4e49d9`, PR `mao2009/license-analyzer-rs#7` stacked on #6). Subagents were
available; the independent reviewer ran as a separate read-only agent.

| Item | Result |
|---|---|
| R19D-CR01 fingerprint normalization | **FIXED.** Fingerprint encoding v2 is domain-separated and length-prefixed (`license-analyzer-rs`). Separator characters, NUL, newlines, empty strings, Unicode, array boundaries, field moves and `None` vs `""` are regression-tested. The RePlay3DO baseline schema v3 stores `fingerprint_version`, identity and the full content record; legacy baselines are migration input only and their approvals are never carried over. |
| R19D-CR02 formal build provenance | **FIXED (tooling).** `scripts/build-provenance.py build/verify` records repository, full commit/tree, HEAD and dirty state before/after, tracked-source digest, Cargo.lock digest, rustc/cargo/target triple, profile/features/command, artifact SHA-256 and build stamp. Verify rejects another commit, dirty tree, changed source/lock/toolchain, swapped binary and tampered manifest. It does not claim bit-reproducible builds; covered/uncovered inputs are listed. The RePlay3DO gate now requires a verified manifest in gate mode. |
| R19D-CR03 diagnostic identity | **FIXED.** `identity` (rule + subject + detected) is separate from `fingerprint` (exact content). Evidence and references are treated as unordered sets; ordered prose is not. The gate classifies added / resolved / changed / relocated / unchanged and explicitly reports an invalidated approval. |
| R19D-CR04 schema/compatibility | **DECIDED, PARTIAL.** `analysis.fingerprint_version = 2` and diagnostic `identity` are required; baseline schema is v3. Report `SCHEMA_VERSION` stays `"1"` with a written rationale (unreleased project, additive fields for deserialization, consumer pins commit + binary SHA-256). A version bump is a follow-up. |
| R19D-CR05 save-state safety | **FIXED/strengthened.** `media_selection` remains an index inside the selected disc; the single-disc, multi-disc, ejected, 1-path-many-media, out-of-range, missing media, outside-root and symlink-escape cases are tested; failed restores leave CPU/RAM/devices/media/frames unchanged. A ZMD multi-media restore test is still missing because the ZMD writer is not public. |
| R19D-CR06 fuzzing/Miri | **PARTIAL.** Seeded `savestate_decode` reached 2025 edges (1,183,412 execs, 900 s, no crash) versus 29 edges from random starts. Four new analyzer targets (fingerprint, structured document, provenance, contract) ran 900 s each with no crash (438 / 4744 / 3049 / 3353 edges). Miri passes the 9 fingerprint tests; the full save-state suite is too slow under Miri (2 MiB RAM + postcard), with 11 tests timing out. |
| R19D-CR07 MCP security | **PARTIAL.** Threat model documented (local vs exposed). `load_state` now opens once and verifies the descriptor target (`/proc/self/fd`) is inside the allowed root on Linux, then reads that same descriptor with a bounded size. Save/media paths keep a documented residual race; no `openat2` yet. |
| License gate | **FAIL maintained: FAILED (8)** - 7 unapproved LIC024 (first-party crates without a license field) and no contract check. No exemption was granted. `cargo deny check licenses` fails on the same crates. |
| PR dependency analysis | PR #6 = one commit (`403e9e0`) on main; PR #7 = seven commits stacked on it. Overlapping files are intentional (`build.rs`, `detect.rs`, `diagnostic.rs`, `provenance.rs`). Main has not moved, so no rebase is required. CI: all jobs pass except "contract change (trust boundary)" on both PRs (bootstrap/trust-boundary setup, documented in `ci-trust-boundary.md`). |
| A/B/C integration | **VERIFIED for compile/tests.** Merge-tree showed only documentation conflicts (A: progress; C: license-audit + progress). A detached integration tree (A `83261cb`, B `02b779f`, C `8fd6bde`, D HEAD) with documentation conflicts resolved to D compiled and passed 497 tests. Verification branch `mao2009/r20-integration-verify` was pushed. Game boot was not attempted. |
| Generic backport | **PARTIAL.** Done in `license-analyzer-rs` (fingerprint identity, report identity, strict schema, provenance manifest, structured documents, ledger error classes). Other analyzer-rs repositories, BiosDevKit and the BIOS repos were not modified in this round. |

## Round 19 results

Round 19 starts from `5ad981a` on `mao2009/r19-d-quality` (independent
worktree `r19-d`). Items D-1..D-9 were discovered in round 17 and were still
open in round 18.

| Item | Result |
|---|---|
| R17-CR01 approval reuse (HIGH) | **FIXED.** Baseline schema v2 records the stable fingerprint, id, severity, disposition, subject, message, detected, location, package name/version/origin, license expression and evidence. Duplicate keys are rejected. An approval clears a blocker only when the key *and* every recorded field match; a changed finding is a new finding. Approvals from legacy schema/1 entries are never carried over (identity cannot be proven). Covered by `scripts/test_license_gate.py`. |
| R17-CR02 contract check (HIGH) | **FIXED.** `check` runs whenever `license.contract.toml` exists and its report is validated like the others. A missing contract is reported as "check not run" and fails gate mode; it is never a compliance pass. This repository has no contract (Owner decision LA-01), so the contract check is currently NOT RUN and the gate fails for that reason in addition to the unapproved blockers. |
| R17-CR03 tool pinning (MEDIUM) | **FIXED.** Gate mode requires the expected full commit, binary SHA-256, build profile and HEAD; a dirty analyzer build is rejected. The report's embedded tool build stamp must equal the binary's `--version`, and `schema_version`/`tool_version` are pinned. |
| R17-CR04 JSON structure (MEDIUM) | **FIXED.** Strict validation of top-level fields, types, enums, `status`, `analysis_scope`, `evidence`, `summary` (including `by_id`) and diagnostics. An unknown severity or disposition is a hard format error (exit 2), never a non-blocking finding. |
| R17-CR05 report mix-up (MEDIUM) | **FIXED.** Report `analysis` identity is validated per command kind (`scan`/`dependencies`/`check`), and all reports must agree on repository, source HEAD, source prefix, configuration digest and tool build. Two reports cannot share an execution session. A dependencies report passed as scan is rejected. |
| R17-CR06 media_selection (MEDIUM) | **FIXED (and the simple `media_paths.len()` validation is REFUTED).** `media_selection` indexes media objects *inside the selected disc image* (ZMD archives can contain several), not entries of `media_paths`; it belongs to `media_index`, is reset on a disc change and survives an eject. Validation now requires `media_index` when the selection is non-zero and never compares it with the playlist length. Ejected, multi-disc and one-path-many-media states decode; an invalid selection fails at restore against the backend and leaves the machine untouched. Tests in `savestate.rs` and `machine.rs`. |
| R17-CR07 baseline diff (MEDIUM) | **FIXED.** `--mode diff` reports added, resolved and changed findings (same id/subject, different fingerprint) and explicitly warns that an approval is not carried over. It shares the R17-CR01 record format. |
| LA17-CR01 build provenance (HIGH) | **FIXED** in license-analyzer-rs. `build.rs` declares HEAD, index, `logs/HEAD`, packed refs and the branch file as rebuild inputs, and uses git only when the enclosing repository is this project. `scripts/verify-build-provenance.sh` passes for consecutive builds after a commit, dirty/untracked, detached HEAD, packed refs, linked worktree, no-git source and a copy vendored in a foreign repository. |
| LA17-CR02 carrier over-exclusion (MEDIUM) | **FIXED** in license-analyzer-rs. Carriers are text documents: programs are excluded (`license-analyze.sh`, `license_check.py`, `LICENSE.rs`), structured license documents are parsed (JSON/YAML/TOML/SPDX tag-value), and an explicit manifest `license-file` is honored. Both false positives and misses are tested. |
| Issue #4 re-verification | **FIXED.** `load_ledger` keeps `NotFound`, `Escape`, `PermissionDenied` and other I/O errors distinct, with regression tests for a missing ledger, traversal, an unreadable file and a directory. |
| license-analyzer-rs pin | `b8ee92c6e52854597c7bc102888edabd04d00bcf` (Draft PR #6), release profile, binary SHA-256 `3d9855ce611232c7411936cb6e50f5688a1ff1958ee32509576f08ddd4289c32`. |
| Fuzzing | `savestate_decode`: 220,549,487 runs in 901 s, no crash, peak RSS 587 MB. Coverage is low (29 edges) because the decoder rejects almost every input at the magic/version header; corpus and dictionary seeding is a follow-up. No new target was added for media/CD/CUE/ZMD/MCP in this round. MCP path-confinement TOCTOU is documented as residual risk with mitigations (`MCP.md`), not claimed fixed. |
| Quality gates | fmt, build, release build, clippy and all workspace tests pass (clippy keeps pre-existing warnings in other crates; CI does not use `-D warnings`). `cargo deny check licenses` still fails on the same unlicensed first-party crates (Owner decision), matching LIC024; it is not exempted. The license gate fails on 7 unapproved LIC024 blockers plus the missing contract. |

## Round 17 results

Round 17 starts from `883f64b` (PR #4, `mao2009/bullhead-r16`) on
`mao2009/bullhead-r17`. Baseline: 381 tests pass.

| Item | Result |
|---|---|
| Operator folio failure | **Not resolved.** `0xD13D1014` is a compile-time constant of the OS error family `0xD13D10xx` (found in the Operator/FileSystem code, not garbage). The operamath module is loaded correctly from disc LBA 306-308 at RAM `0x040F00` (bytes match the image), the private folio node is byte-identical to 5DO's, and a `$tasks/shell` task object exists. The module entry still never runs, so `OpenFolio("Operamath")` fails and the shell task is not found. Next blocker: why the loaded modules are not started. |
| XBUS interrupt (R16-CR02) | The interrupt request is device-level again, not gated by the MMIO window: `take_interrupt` sees drive and controller conditions while another slot is selected. `poll_value` stays windowed. Tested. |
| XBUS status API (R16-CR03) | `has_status` is documented and tested as the selected-window view; `has_data` as physical device state used by DMA; peeks are side-effect free. |
| Poll reset (R16-CR04) | A `POLL_RESET` write clears every condition bit (not only ERROR), the FIFOs, a half packet, pending sectors, the interrupt latch and controller state; the resulting state passes `validate_state`. Tested. |
| Media selection (R16-CR01) | `media_index` must address a saved path (this also rejects an index with no paths); an ejected tray with index and selection stays valid because it is reopened then ejected on restore. Tested. |
| Save durability (R16-CR08) | The rename is the commit point. A directory-sync failure after it returns the new `DurabilityUnknown` error instead of pretending the old state is intact; no equivalent on Windows, documented. |
| XBUS comments (R16-CR09) | Open-bus behaviour documented where the old text said reads return zero. |
| license-analyzer-rs | Issue #4 fixed (missing ledger is `NotFound`, not `Escape`), LIC010 false positive fixed (program extensions are not license carriers), build provenance (`--version`) added. Draft PR #6 at `403e9e0`. |
| License quality gate (R16-CR05..07) | `scripts/license_gate.py` validates the JSON (schema, tool version, status, summary consistency) and implements report/gate/baseline/diff. Baseline recorded, gate correctly fails on the 7 unapproved first-party blockers, diff is 0 added / 0 resolved. No exemption is approved. |
| Fuzzing | `cargo +nightly fuzz` target `savestate_decode` added. See the final report for the measured runs; no crash was found. |
| Tests | `cargo test --workspace`: 384 passed, 0 failed. |

## Round 16 results

Round 16 starts from the merged `mao2009/bullhead-r15` (`3788d68`) and
`mao2009/bullhead` (`1a067af`) on `mao2009/bullhead-r16`. Baseline after the
merge: 368 tests pass.

| Item | Result |
|---|---|
| Save-state security (R-01..R-04) | Header/payload version mismatch rejected; states written through an exclusive random temp file in the destination directory then fsynced and renamed (symlink replaced, not followed; failures keep the old state and remove the temp file); reads go through one handle with a hard 64 MiB `take` limit; every device validates its decoded invariants (ARM pc/mode, MADAM sizes/VDL/width, CLIO counters, DSP phase/pc, CD-ROM FIFO/packet/pending-sector bounds, media index, input selection, swap policy) and a mutation test feeds crafted payloads to the decoder. |
| CD-ROM (R-05..R-07) | Controller responses now assert the interrupt line like the poll register; the controller reply queue is bounded; disc change clears drive state but preserves bus-level controller state (documented and tested); `0xE1` documented as the observed controller persona (`0xE3` minus double speed), not "READY only". |
| XBUS per-device windows | The drive FIFOs/conditions are visible only through device 0, the controller through `0x0F`; other slots read an open bus (conditions high, status/data `0xFF`) and their writes are discarded. This removed a 15x response replay loop. |
| Command framing | `ABORT (0x08)` executes on its opcode byte alone, and `ABORT`/`FLUSH` answer with the 31-byte padded status. Previously a one-byte ABORT swallowed the next six command bytes and desynchronised the stream. |
| Boot milestones | With oss-3do-bios (pinned build of `72caebf`, sha256 `22a16ce7...`) and Psychic Detective Disc 1: BIOS_RUNNING, CD_ACCESS_REACHED, OS_LOADED, OS_KERNEL_RUNNING, XBUS_PROBE_COMPLETED, CD_DRIVER_INITIALIZED, DMA_TRANSFER_VERIFIED, FILESYSTEM_READY. 147 sectors read, 86 XBUS DMA transfers. The next blocker is Operator folio startup: `couldn't open 'Operamath' folio, err -784527340` and `no shell task`. LaunchMe is not loaded and no game code runs. |
| DMA evidence | A DMA target buffer was matched byte-for-byte against the disc image (LBA 306 user data at RAM `0x36500`), so the transfers move real sector data, not just a counter. |
| 5DO reference | 5DO 1.27.0 with the same oss BIOS and disc reaches the game: single READ_ID, mode set, then continuous READs. Its command trace was used as the reference for the XBUS and framing fixes. |
| license-analyzer-rs | v0.1.0 (`df9dc1b`) integrated as a development tool (see `docs/license-audit.md` 16.8). 7 MERGE_BLOCKER findings, all LIC024 on first-party crates without a license field (Owner decision); no third-party license finding. |
| Tests | `cargo test --workspace`: 381 passed, 0 failed (368 baseline + 13 new). |

Environment limits: no original 3DO BIOS is available on this host, so the
pure-BIOS configurations (A/C) could not be run; the comparison uses
oss-3do-bios with RePlay3DO (D) and with 5DO (B). The oss-3do-bios worktree is
shared with another session and is being rebuilt concurrently, so its build is
pinned by commit and sha256 for these results (a later uncommitted build read
only 8 CD commands).

## Round 15 results (in progress)

Round 15 runs from `c4c1e2b` on `mao2009/bullhead-r15` (Draft PR #1 target).

| Item | Result |
|---|---|
| ZMD | `zmd-core` 0.1.0 -> 0.2.0; `zip` 2.6.1 -> 9.7.3; RUSTSEC-2026-0548 no longer in the tree. The MODE1/2048 cooked-sector offset test still passes and a new two-media archive test covers disc selection. |
| Save states | `bincode` 1.3.3 -> `postcard` 1.2.0 (RUSTSEC-2025-0141 cleared), `STATE_VERSION` 4, bounded decode with truncation/trailing/oversized/crafted-length tests. |
| Advisories | `cargo deny check`: advisories ok, bans ok, sources ok. `licenses` still fails only for the eleven first-party crates without a `license` field (Owner decision). |
| DSP provenance | Shifter selector, CLIP direction, feedback composition and ALU decode re-derived; shift amounts, CLIP guard, feedback layout and ALU code map remain interoperability data. |
| CLIO provenance | CSTAT write handler restated field by field with a table-driven test; behaviour checked for all 65,536 old/written byte pairs. |
| MADAM provenance | VDL modulo width decode documented and derived where possible; wide-mode widths remain interoperability data. |
| Kernel diagnostics | Writes to MADAM `ID` are captured as the OS kernel debug stream and exposed in the CLI JSON (`diag`), which makes OS boot messages visible. |
| PC trace | The trace ring now evicts, so `--trace-pc` is bounded by its limit instead of growing without bound. |
| Frontend | RetroArch 1.22.2 loads the release core; Psychic Detective Disc 1 renders its boot splash at 2400 frames (960x720 screenshot, 98.27% non-black). D no Shokutaku Disc 1 stays on the boot/OS screen. |
| Boot status | Before the round-15 CD fix the OS retried the shell launch 20 times and hung in `give up` (53 CD commands). The XBUS poll register is now one shared latch that powers on as `0x0F` (matching the FiveDo reference trace), the drive FIFO window is not gated by the selected device, and `0x02`/`0x85`/`0x09` are answered: the OS now passes the give-up loop, reaches the drive-init sequence and issues 78 CD commands. The next blocker is a wait after the `0x80` data-path-check sequence. Game boot is still not reached; FiveDo boots the same BIOS/disc further. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.7. |

## Round 14 results

Round 14 ran large parallel development at HEAD `6e5ee23` on
`mao2009/bullhead` (Draft PR #1).

| Item | Result |
|---|---|
| XBUS device gating | The CD-ROM answers only for XBUS device 0; device `0x0F` is the controller with its own poll/status/READ_ID path; other devices are absent. Before this the OS device table held 14 phantom drives (the reference holds only device 0). |
| R-01 / R-02 | One documented CD status-byte rule; `0x82`/`0x00` replay the last command status; explicit media presence; media-change raise/clear unified. |
| R-03 | Per-CEL work budget covers perspective texels and scanline rows, not only drawn pixels. |
| R-05 | `d-a.out` / `pd-diag.out` run logs removed and ignored. |
| R-06 | DSP registers decode only in the low 1 KiB window; semaphore handshake modelled. |
| R-07 | CD sub-word byte lanes; width-independent XBUS DMA trigger; short DMA no longer padded with zeros and no longer claims completion. |
| Security | Save-state media paths confined to the allowed root; MCP memory-tool address truncation rejected; ZMD MODE1/2048 sector shift fixed; CEL denial-of-service bounded. |
| CPU | ARMv3 halfword-store encodings trap as undefined; spec-derived differential and semantics tests. |
| MADAM/VDL | Colors-only control word, 5-bit palette window, background channel truncation, CCoB video-memory bound. |
| Libretro | Clamped video dimensions, negotiated pixel format, joypad mapping, audio remainder, FFI guards. |
| License | `CONTRIBUTING.md` + `DCO` added; provenance ledger updated. No LICENSE file and no `license` field remains an Owner decision; verdict unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`. |
| Tests | `cargo test --workspace`: 351 passed, 0 failed. |
| Frontend | RetroArch 1.22.2 loads the release core and runs 1200 frames of Psychic Detective Disc 1 (exit 0, non-black output). |
| Independent review | 0 MERGE_BLOCKER; 3 MEDIUM and 5 MINOR findings, MEDIUMs fixed with tests. |

Boot status: the OS boots, shows the disc banner, reads 137 sectors of the
in-disc OS and then stops. The reference at the same point continues with
`0x02/0x8B/0x8C/0x8D/0x85/0x09` and streams the game in 24-sector reads;
RePlay3DO instead repeats `READ_ID`/last-status polls and never loads
`LaunchMe`. The next blocker is the OS wait on XBUS device-1 status after the
OS image load.

## Round 10 results

| Item | Result |
|---|---|
| First divergence cause | CD-ROM poll returned 0 during a READ transfer (the 0x530 branch is `BLNE`, Z-flag only, not a signed `BLT`) |
| CD-ROM poll | Reports data-ready/status-ready; Boot ROM drains real sectors |
| CD-ROM FIFO width | Byte-wide for 32/16-bit reads (guest drain loop is `LDR` + `STRB`) |
| Sectors consumed | 137 by frame 1200, 0 XBUS DMA |
| OS load | In-disc OS (`Sherry`/`Operator`/`FileSystem`) present in RAM; control transfer to DRAM confirmed |
| CPU stall | Early-OS FIQ loop fixed (CLIO timer layout, VINT0/VINT1 bits); CPU now runs the OS |
| `0x83` READ_ID | Not the first-divergence cause (refuted), but the OS now issues it and it remains unsupported |
| Game boot | Not reached |
| RetroArch | Core loads and runs 600 frames under RetroArch 1.22.2 (headless Xvfb/llvmpipe) |
| Similarity v2 | 0 whole-file flags, 1 local flag (0.649, normalization false positive), fixtures 6/8 expected, 0 false positives |

## Round 9 results

| Item | Result |
|---|---|
| Poll register | Split into control (power-on 0x80, clear-on-write) and response-pending state |
| Zero command | Returns the observed 0x82 response |
| Divergence method | Aligned instruction windows after the fifth command packet |
| First divergence | 35,143 instructions after the packet: reference branches at PC 0x530 on a driver state variable; RePlay3DO falls through |
| CD commands | 8 by frame 1200 |
| Sector consumption | 0 |
| OS load | not reached |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |

## Remaining blockers

1. CD-ROM response stream: the driver state differs after the read packet.
2. OS load and game boot.
3. Legal review of the FreeDO/Opera knowledge clause.
4. Owner decisions: license, merge/tag/release, advisories.

## Elapsed time

See the final report.
