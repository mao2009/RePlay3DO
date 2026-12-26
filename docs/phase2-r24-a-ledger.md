# Phase 2 Round 24 — Lane A ledger (CR23-04 ABORT branch input / first divergence)

Model: `iceman-contributor-free` (opencode-go), no model switch. Base: `59adfdd99c21749df292329198f4ed603fd950c7` (`phase2/r24-a-boot`, R23 integration). Cwd/worktree only: `/tmp/r24-a`. No other worktree/main/remote touched. Time-boxed.

## Scope / constraint

Goal: find the guest branch input that selects ABORT (case 3) on RePlay vs SET_MODE on Opera, trace it upstream to its generation source, and identify the first emulator-side wrong hardware-observed value or state transition. No BIOS-address hardcode, no type forcing, no SWI return faking, no guest-RAM forced writes, no media-specific hacks, no Opera code porting, no ABORT suppression, no SET_MODE forcing, no FIFO content invention. Diagnostic observation only; no product code changed.

## Inputs (FACT)

| Item | Value |
|---|---|
| Pinned BIOS | `oss-3do-bios` pinned (`22a16ce7...`), 1048576 bytes (local path outside repo) |
| Fixed BIOS | `oss-3do-bios` fixed (`1f296771...`), 1048576 bytes (local path outside repo) |
| Disc | MEDIA-B-D1 (owner-managed local pairing; real name/path withheld) |
| NVRAM | fresh / none |
| RePlay3DO | release `replay3do` built from this worktree (`59adfdd`) |
| Opera ref | local compare workspace present (`~/work/5do-opera-compare` exists) but no runnable Opera `replay3do-trace` binary located there this round; Opera-side runtime capture NOT RUN (see limits). R23 Opera evidence reused as reference only where explicitly marked. |

MEDIA-B-D1 was pinned by matching both required anchors on RePlay+fixed BIOS, fresh NVRAM: watch `0x001fd574-0x001fd577:w=0x1f` => frame 512 (31-byte copy, context `0x001fd520`, dest `0x001fd6c0`), and `--break-pc 0x3fa28` => frame 812, `r0=0xD13D1014` (raw JSON `registers.r[0]`).

## Baseline (OBSERVED, RePlay, fixed BIOS, MEDIA-B-D1, no intervention)

- `debug --frames 900 --break-pc 0x3fa28 --json`: stop breakpoint @ `0x3fa28`, frame 812, `r0=0xD13D1014 r1=0x93 r2=0x1fd3c0 r3=0x26838 r14=0x3 r15=0x3fa28 cpsr=0x20000010` (usr). SWI 0x10025 still fails (same as R23).
- `trace --watch 0x001fd574:w=0x1f`: frame 512, watchpoint write address `0x1fd574` value `0x1f` (31-byte count). Confirms R23 fixed-BIOS anchor.
- `trace --break-pc 0x2aa5c`: frame 512, breakpoint `0x2aa5c` (ABORT byte write in 0x2aa00 send loop, count!=7 path). Registers at break: `r0=0x1fd6b9 r1=0x0 r2=0x03400500 r3=0x08 r4=0x1fe830 r5=0x1fd520 r6=0x03400500 r8=0x1fd6b8 r9=0x1 r14=0x2aaf0 r15=0x2aa5c cpsr=0x200000d3` (svc). Matches R23: ABORT byte 0x08, source item+0xc8 (`0x1fd6b8`), count 1.

## Upstream branch trace (OBSERVED, RePlay fixed BIOS)

### 1) ABORT send path (confirms R23)
- `0x2aa5c` is the 1-byte send loop store to `0x03400580` (disasm: `0x2aa00` builds XBUS base, `0x2aa08` branches to non-7-byte path when count!=7; loop stores `[r0++] -> [0x03400580]`).
- Instruction trace tail: `0x2bc1c` dispatch (`LDR pc,[r1,r5,lsl#2]`, table `0x35154`, r5=3) -> case 3 handler `0x2b738` -> `0x2aa70` drain-then-send -> send loop `0x2aa5c`.
- `0x2bc1c` dispatch (frame 512, r5=3): reads selector `r5 = [context+0x34] = 3`, `r0 = [context+0x30] = 0x32e9c`, dispatches case 3 (`0x2b738`). Previous dispatch for same context was r5=2 -> case 2 (`0x2b7a8`).

### 2) Who set selector=3 (ABORT case) (OBSERVED)
Write-trace on `context+0x34` (`0x1fd554`) shows the frame-512 deciding writes:
- frame 512 pc `0x3146c`: `strb r0,[r8,#0x34]` value 2 (old 3) — context `0x1fd520`.
- frame 512 pc `0x314f8`: `strb r0,[r8,#0x34]` value 3 (old 2) — context `0x1fd520`.

Both are inside function `0x31438`.

### 3) The actual branch input in 0x31438 (OBSERVED — key finding)

Disassembly / trace of `0x31438` (send-command routine, item=r4, cmd=r1, param2=r2, param3=r3):
- stores cmd to `item+0xc8` (`0x31460`), sets `context+0x34=2` (`0x3146c`), sets up 1-byte case-2 read with dest=`item+0xd0`, count=1 (`0x31480/0x31488`).
- calls dispatch `0x34ad4` (`0x314b4`) which runs case 2.
- case 2 (`0x2b7a8`, 1-byte path): reads one byte via `0x2a288` (select/poll-status read, `0x03400500/0x03400540` path per R23) and stores it to dest (`item+0xd0`), sets `context+0x54=1`.
- after return: loads `byte [item+0xd0]` (`0x314e4`) and compares to `0xFF` (`0x314e8`).
- **if == 0xFF**: returns error (does NOT send command).
- **if != 0xFF**: sets `context+0x34=3` (`0x314f8`), sets command source=`item+0xc8`, command length = 1 when cmd==8 else 7 (`0x31500-0x31510`), sets dest/count for drain (`0x31560` count=0x20, dest=item+0xd0), then dispatches case 3 (`0x315f8`) which performs drain-then-send (ABORT).

Frame-512 instruction-trace evidence (the ABORT-triggering call, entry at `0x31438` lr=`0x322ac`, call site `0x322a8`):
- entry regs: `r0=item=0x1fd5f0 r1=0x08(cmd ABORT) r2=0x1f r3=0x0`.
- at `0x314e4`: `ldrb r0,[r4,#0xd0]` loaded `r0=0x00000010` (poll/status byte = `0x10`).
- at `0x314e8`: `teq r0,#0xff` -> not equal.
- at `0x314f4/0x314f8`: set selector to 3 (ABORT path taken).

So the guest branch input that gates ABORT send is: **poll/status byte == 0xFF ? bail : send ABORT**. The observed value was `0x10` (not 0xFF), so guest took ABORT path.

### 4) Upstream caller (OBSERVED)
- `0x31438` called from `0x322a8` (lr `0x322ac`) with cmd=8.
- `0x3229c` block: `mov r3,#0; mov r2,#0x1f; mov r1,#8; bl 0x31438; return 0`.
- `0x3229c` reached via `0x31748` switch (function prologue `0x31748`, dispatch on `item+0xff` at `0x31774/0x3178c`): case `0xc` (`0x317c4`) -> `b 0x3229c`.
- State-machine writes to `item+0xff` (`0x1fd6ef`) around the event (write-trace): frame 512 `0x32828` set `0xb` (old 0xa), frame 512 `0x32260` set `0xc` (old 0xb); then case 0xc sent ABORT.
- Case 0xb handler is `0x31e9c` (switches on `context+0x34` minus 1; selector-3 path returns 0; selector-1/2/4/5 paths perform actions and keep/adjust state). The 0xb->0xc transition source is `0x3225c-0x32268` (sets 0xc, returns 1) — reached from case 0xb handling (not fully unwound this round).

### 5) Poll/status and FIFO semantics (OBSERVED)
- The byte compared at `0x314e4` is the value returned by case-2/`0x2a288` (poll register read `0x03400540` path), not a FIFO data byte. Observed value `0x10` = POLL_RESPONSE bit set, other bits clear.
- `0x2a288` read of `0x03400540` was not separately event-logged with value in this trace (MMIO log captured MMIO events; poll read value is visible only indirectly via the stored byte / instruction trace). The stored/compared byte is `0x10` (OBSERVED).
- R23 iter 4 (same fixed-BIOS path) observed 0x2aa70 drained 2 FIFO bytes `0x10,0xe3` before sending ABORT. Those are FIFO data bytes (status FIFO), different from the poll-status byte. They correspond to a 2-byte READ response (`[CMD_READ=0x10, drive_status]` shape per `cdrom.rs`; note: this shape is also used by successful READ initial response and by failed READ, so bytes alone do not prove READ failure vs success — side effects do).

### 6) Command stream before ABORT (OBSERVED, RePlay fixed BIOS)

MMIO writes to `0x03400580` (command FIFO) captured from event trace (588 total byte writes). Last recorded commands (before 0x2aa5c ABORT write, which was not executed because breakpoint stopped before it):
- frame 219: `SET_MODE 09 04 01 00 00 00 00` then READs `10 00 02 00 00 00 01`, `10 00 03 0c 00 00 01` ...
- frame 220: repeated READs `10 00 06 03 00 00 01`, `10 00 06 04 00 00 01`, `10 00 06 05 00 00 01`, `10 00 06 06 00 00 01`, `10 00 06 07 00 00 03` (last logged; MSF advancing, count varies).
- No command writes at frame >= 500 in log; ABORT (`0x08`) at frame 512 was about to be written when breakpoint hit.

This shows the guest was issuing READ (0x10) commands in the window leading up to the ABORT decision. (OBSERVED)

## Supervisor bit3-latch hypothesis (time-boxed check)

Hypothesis: `rmw_base`/`write_poll` masks/clears latched poll bit3 on upper-lane subword poll write, losing latch visibility; guest may read bit3 before ABORT decision.

- (1) Guest poll bit3 read before ABORT decision? **REFUTED for this blocker.** The ABORT-gating branch in `0x31438` compares the polled status byte to `0xFF` only (`0x314e8 teq r0,#0xff`); it does not test bit 3. Observed poll byte was `0x10`.
- (2) Subword writes to poll before frame 512 on RePlay? **NOT OBSERVED.** Poll-register MMIO writes (`0x03400540..0x03400543`) total 58, all to address `0x03400540` exactly. Values: `0x01,0x02,0x03,0x10,0x20,0x21` (no `0x08` bit, no upper-lane addresses). Last writes frames 220-221.
- (3) Opera bit3 latch behavior at equivalent poll reads? **NOT RUN** (no runnable Opera trace binary located this round).

Verdict: bit3 latch visibility is a valid FOLLOW_UP defect per supervisor, but **not the ABORT-branch input for this blocker** (guest never reads/tests bit3 in the gating path; no poll bit3/subword-upper-lane writes observed before frame 512).

## Hypotheses tested

| Hypothesis | Result | Evidence |
|---|---|---|
| Poll bit3 latch loss feeds ABORT branch | REFUTED (this blocker) | 0x31438 tests ==0xFF only; no 0x08 poll writes; no upper-lane poll writes |
| ABORT chosen because poll status was 0xFF (no device) | REFUTED | poll/status byte at 0x314e4 was 0x10 |
| ABORT response/FIFO shape wrong | NOT INDICATED (reused R23) | R23: drain bytes 0x10,0xe3 then 31-byte ABORT response shape matched code; not re-proven here |
| Guest ABORT is accidental send-loop corruption | REFUTED | ABORT sent intentionally via 0x31438->case3->0x2aa70 drain-then-send (same as R23 iter 4) |
| Divergence is command-sequence level (READ vs SET_MODE) not poll-status byte | SUPPORTED / HYPOTHESIS | RePlay last commands are READs (0x10, frames 219-220) and drained FIFO bytes before ABORT are `10 e3` (READ response shape); R23 reports Opera saw SET_MODE `09 e3` responses repeatedly. Not proven as emulator defect (could be earlier guest-state divergence). |

## Root-cause verdict

**NOT PROVEN to an emulator-side fix point.** (No product fix.)

Narrowed (OBSERVED): the guest ABORT decision is deterministic in `0x31438`: it reads poll status (0x03400540 via case 2/0x2a288), sees `0x10` (response pending, not 0xFF), and proceeds to send ABORT (cmd 0x08) through case 3. The call comes from state-machine case 0xc (`0x31748` switch on `item+0xff`, frame 512 transition 0xb->0xc). The pending FIFO response drained before ABORT was `0x10 0xe3` (READ response opcode 0x10), while R23 observed Opera draining/receiving `09 e3` (SET_MODE) responses in the equivalent window. RePlay command log shows READ commands issued at frames 219-220.

This points the next investigation at **why RePlay is in a READ-response/READ-command sequence where Opera is in a SET_MODE-response sequence** (command/state divergence earlier than the ABORT send), not at the ABORT send itself or poll bit3. The first wrong emulator-side value/transition is still UNKNOWN.

## What remains (next precise step)

1. On Opera fixed BIOS + MEDIA-B-D1, capture the equivalent state-machine transition (`item+0xff`, context `+0x34`) and the 0x31438 poll/status byte + drained FIFO bytes at the equivalent point (if reached) to confirm whether Opera reaches case 0xc/ABORT at all or takes a different branch.
2. Compare command streams (0x03400580 writes) on Opera vs RePlay from boot to the divergence: identify the first command that differs (READ issued vs SET_MODE issued) and the guest-visible input that selected it.
3. If command streams diverge, trace that earlier decision to its hardware-observed input (poll/FIFO/status/sector/data-ready/timing).
4. Only after (3) proves an emulator-side wrong value, apply minimal fix in cdrom.rs/bus.rs with a regression test.

## Product changes

None.

## Validation

- `cargo test -p replay3do-core --lib cdrom -- --nocapture` => 70 passed, 0 failed (no product code changed).
- `cargo fmt --all --check` => PASS.

## Evidence quality

- OBSERVED: all RePlay register/trace/disasm/write-trace/command-log facts above (this round).
- OBSERVED (reused from R23, not re-captured this round): Opera 2-byte `09 e3` SET_MODE responses in equivalent window; drained bytes `10 e3` before ABORT on same path.
- NOT RUN: Opera runtime comparison this round (no runnable Opera trace binary located in compare workspace).
- NOT PROVEN: emulator-side defect / first wrong hardware-observed value.

## Iteration 2 (supervisor follow-up)

### Task 3 (FOLLOW_UP defect, proven by code) — DONE
- Fixed poll reset bit3 latch visibility on unrelated subword RMW:
  - `cdrom.rs`: `rmw_base()` poll now returns `self.poll & 0x0F` (preserve bit3 latch) instead of `& 0x07`.
  - `cdrom.rs`: added `write_poll_merged_upper()` to latch bits 0-3 / apply power-on clear but NOT trigger reset (upper-lane RMW cannot intentionally set bit3).
  - `bus.rs`: byte/halfword XBUS RMW now routes poll-register merges to `write_poll_merged_upper()` when merged value has bit3 set but the written lane did not set bit3 (covers upper-lane and any preserved-bit3 case); explicit/direct writes still go through normal `write()` and trigger reset.
- Regression test added: `bus::tests::xbus_poll_upper_lane_rmw_preserves_reset_latch_without_retrigger` (upper-lane byte+halfword RMW preserves bit3 readback and does not retrigger reset; explicit 32-bit bit3 write still triggers reset).
- Existing `xbus_poll_rmw_does_not_retrigger_reset_from_latched_bit` still passes.

Validation (this iteration):
- `cargo test -p replay3do-core --lib cdrom -- --nocapture` => 73 passed, 0 failed.
- `cargo test -p replay3do-core --lib bus -- --nocapture` => 67 passed, 0 failed.
- `cargo test -p replay3do-core --lib nvram -- --nocapture` => 19 passed, 0 failed.
- `cargo fmt --all --check` => PASS.

SWI verdict unchanged (no ABORT-path fix attempted): RePlay fixed BIOS + MEDIA-B-D1 baseline remains `r0=0xD13D1014` frame 812 (not re-run this iteration; code change is poll-RMW only, unrelated to ABORT branch).

### Task 1 (0xb->0xc unwind, RePlay fixed BIOS) — PARTIAL

OBSERVED (write-trace `item+0xff` = `0x1fd6ef`, frame 512 ABORT window):
- frame 512 `0x32828`: `item+0xff` = `0x0b` (old `0x0a`)
- frame 512 `0x32260`: `item+0xff` = `0x0c` (old `0x0b`)
- then `0x31748` switch dispatches case `0xc` (`0x317c4`) -> `0x3229c` -> `0x31438(cmd=8 ABORT)`.

OBSERVED (state machine): `0x31748` reads `item+0xff` and dispatches cases 0..0x12. Case 0xb = `0x31e9c`. Case 0xc = `0x3229c` (sends ABORT).

OBSERVED (case 0xb handler `0x31e9c`): loads `context = [item+0x94]` (r5), reads `context+0x34` selector, dispatches on `(selector-1)`:
- selector 1 -> `0x31f48` (large path)
- selector 2 -> `0x31eec`: calls `0x32cc8`, sets `item+0xff=0xb`, returns 1
- selector 3 -> `0x31ee4`: returns 0 (no-op)
- selector 4 -> `0x31f04`: calls `0x32d78`, sets `item+0xff=0xb`, returns 1
- selector 5 -> `0x31f1c`: copies, sets `item+0xff=0xb`, returns 1
- selector 9 -> `0x31ed8`: calls `0x31438(cmd=7)` then returns 0

The 0xb->0xc transition writer is `0x3225c-0x32268` (`strb #0xc,[r4,#0xff]; return 1`), but the exact case-0xb subpath that reaches `0x32260` was not fully unwound this iteration (needs trace from 0x31e9c entry in the same frame-512 window).

OBSERVED (READ result/command state): last logged command FIFO writes were READs at frames 219-220 (opcode 0x10, advancing MSF, last `10 00 06 07 00 00 03`). The 2-byte FIFO bytes drained before ABORT send were `0x10 0xe3` (R23 evidence; same shape as READ response / failed-READ response per cdrom.rs). I did not confirm READ side effects (success vs bad-range error, pending_sectors, last_read_error) at frame 512 in this iteration.

HYPOTHESIS: case 0xb reaches 0x32260 after observing a READ completion/response condition that guest interprets as needing ABORT+retry; the differing READ-vs-SET_MODE command/response sequence (RePlay READs / R23-observed Opera SET_MODE responses) is the upstream divergence, but not proven.

### Task 2 (Opera comparison) — NOT RUN

- No runnable Opera `replay3do-trace` binary was located in the compare workspace referenced by R23. A different Opera codebase (`opera-r13`) exists locally but is a different repo/commit than the R23 reference and was not instrumented/built for this comparison (avoided risky source changes under timebox). No Opera source was modified.
- Therefore no Opera command-stream/state-machine diff was captured this iteration.

### Residual / next precise point

1. Capture the frame-512 case-0xb (`0x31e9c`) execution on RePlay: which context+0x34 selector value and which subpath reaches `0x32260`? (break/trace 0x31e9c/0x32260, dump context fields and item state).
2. Confirm READ side effect at the moment of ABORT: was the last READ successful (transfer started) or failed (bad range / read_range_valid false / last_read_error)? Correlate with `10 e3` response.
3. On Opera fixed BIOS + MEDIA-B-D1, capture equivalent command stream and item+0xff/context+0x34 transitions (build local trace binary/instrumentation in the R23-referenced compare workspace; revert after).
4. If command streams diverge, identify first differing command and the guest-visible input that selected it; trace to emulator-side wrong value only then.

## Iteration 3 (supervisor follow-up: Opera command-stream diff)

### Setup (OBSERVED)
- Opera reference: local compare workspace `opera-libretro` at clean `dev/replay3do-trace@a2a5859` (verified clean before/after; no source changes). Existing run `runs/D_fix_3000` confirmed same fixed BIOS (`1f296771...`, "OSS 3DO BIOS") + MEDIA-B-D1 via metrics (paths not recorded here). A fresh 700-frame run was executed from a /tmp copy built from the clean source with `OPERA_XBUS_TRACE=1`; XBUS log captured from harness run log. No changes to original Opera workspace.
- RePlay: same fixed BIOS + MEDIA-B-D1, frame-512 ABORT breakpoint run (iteration 1), full command stream extracted from MMIO 0x03400580 writes.

### Command-stream diff (OBSERVED, same fixed BIOS + MEDIA-B-D1)

Opera (700 frames, full captured stream, 126 packets):
- #0 `82` GET_STATUS (pc 03004b40, ROM)
- #1 `8b` READ_DISC_INFO
- #2 `8d`
- #3 `8c 00 01 ...` SET_SPEED
- #4-#64 `10 00 02 00..3e 00 00 01` READ 61 sectors (00:02:00 -> 00:02:3e) (pc 03004d0c, ROM)
- #65 `83` READ_ID (once) (pc 0002aa18, DRAM guest path)
- #66 `82`, #67 `80`, #68 `02`, #69 `8b`, #70 `8c`, #71 `8d`, #72 `85`
- #73-#77 `09 00..04 ...` SET_MODE sequence (5 packets)
- #78-#125 `10 00 02 00 ...` READs (48 packets, continuing) — no ABORT

RePlay (to frame-512 ABORT breakpoint, 84 packets):
- #0-#49 `10 00 02 0d..3e 00 00 01` READ 50 sectors (00:02:0d -> 00:02:3e) (pc 0x3004d08, ROM) — **starts at 00:02:0d, skips first 0x0d sectors**
- #50-#64 `83` READ_ID repeated 15 times (pc 0x2aa14, DRAM)
- #65 `82`, #66 `80`, #67 `02`, #68 `8b`, #69 `8c`, #70 `8d`, #71 `85`
- #72-#76 `09 00..04 ...` SET_MODE sequence (5 packets) — identical
- #77-#83 `10 00 02 00 ... 00 06 07 00 00 03` READs (7 packets) — then guest enters ABORT path (0x08 not written; breakpoint before store)

### First differing command (OBSERVED)

**Packet #0 differs.**
- Opera: `82 00 00 00 00 00 00` (GET_STATUS) from ROM pc `03004b40`.
- RePlay: `10 00 02 0d 00 00 01` (READ MSF 00:02:0d count 1) from ROM pc `3004d08`.

Same fixed BIOS, same media, fresh NVRAM, no intervention. The guest/BIOS ROM path selected a different first command.

### Additional divergences (OBSERVED)
- Opera initial ROM READ batch: 61 sectors starting at 00:02:00. RePlay: 50 sectors starting at 00:02:0d (offset differs).
- RePlay issued READ_ID (`83`) 15 times; Opera issued READ_ID once.
- Middle setup sequence (`82,80,02,8b,8c,8d,85,09x5`) is identical.
- Post-SET_MODE READs: both start at 00:02:00. Opera continues (48+ packets through 700 frames). RePlay stops after 7 packets and enters ABORT (case 0xc) at frame 512.

### Classification
- OBSERVED: command streams differ from packet #0 (GET_STATUS vs READ) on same fixed BIOS + same media.
- OBSERVED: READ_ID retried 15x on RePlay vs 1x on Opera.
- OBSERVED: post-SET_MODE READ count diverges (7 then ABORT on RePlay; continues on Opera).
- INFERRED: earliest divergence (packet #0) is likely driven by a guest-visible hardware/boot state difference (XBUS/CDROM status/poll/response/FIFO state seen by ROM code), causing different ROM dispatch path. Not yet traced to a specific register/value.
- NOT PROVEN: which emulator-side wrong value/state causes the packet-#0 divergence (and whether the later READ_ID retry / ABORT are consequences of the same root cause).
- UNKNOWN: the exact guest branch in ROM (03004b40/3004d08 area) that selects GET_STATUS vs READ and its hardware-observed input.

### Root-cause verdict
**NOT PROVEN.** Stronger narrowing: the first guest-visible command divergence is at packet #0 (ROM path), not at the ABORT send. ABORT is downstream. The likely single root cause is an early CDROM/XBUS hardware-observed state/value mismatch causing ROM to skip GET_STATUS/READ_DISC_INFO/READ_ID init and to start READ at a different MSF, then retry READ_ID 15x; but the specific wrong value is not yet identified.

### Next precise point
1. On RePlay fixed BIOS, break/trace the ROM path around `0x3004b40/0x3004d08` (first command dispatch) and capture the hardware-observed input (poll/status/response bytes/registers) that selects READ vs GET_STATUS.
2. Capture same ROM decision point on Opera fixed BIOS (env-gated PC/register trace in /tmp build) and diff the input value.
3. Map the first differing input to a specific CDROM/XBUS register/FIFO/state in cdrom.rs/bus.rs; only then patch minimally with regression test and RAW-JSON SWI verification.

No product ABORT-path fix applied.

## Iteration 4 (supervisor follow-up: packet-#0 ROM-branch input)

### RePlay (fixed BIOS, MEDIA-B-D1, fresh NVRAM)

OBSERVED (instruction trace, break at 0x03004d08 first READ write):
- First XBUS MMIO to 0x500/0x540/0x580 occurs at frame 48 (no w-sel, no w-poll, no r-poll before that). First observed sequence at frame 48: `r-poll(0x3400540)=0x10 pc=3004d80`, then reads status bytes `0x10,0xe3`, poll returns 0, then ROM writes READ command `10 00 02 0d 00 00 01` from pc 0x3004d08..0x3004d20.
- ROM path to 0x03004d08: function 0x03004c04 (called from 0x030027a8) checks BIOS data struct at 0x5818 (r4=0x5818). At 0x03004c70 `ldrb r3,[r4]` => 0; at 0x03004c84 `ldrb r3,[r4,#1]` => 0; range checks lead to 0x03004cd0 which builds/sends READ. (Instruction trace captured.)
- Write-trace on 0x5818..0x581f: frame 1 pc 0x3005034 clears 0x5818/0x581c; frame 30 pc 0x3004a20 clears 0x5819; frame 31 pc 0x3004d00 stores 1 to 0x5819 just before first READ byte write. No prior init writes matching Opera's GET_STATUS-prep path observed.

### Opera (fixed BIOS, MEDIA-B-D1, fresh NVRAM, 700-frame harness run, OPERA_XBUS_TRACE)

OBSERVED (harness XBUS log, first 30 XBUS lines):
- `w-sel pc=03004990 addr=500 val=0x00`
- `w-poll pc=03004994 addr=540 val=0x80` (power-on clear)
- `r-poll pc=030049c0 addr=540 val=0x00`
- `r-poll pc=030049d0 addr=540 val=0x00`
- `r-poll pc=03004a00 addr=540 val=0x00`
- then `w-cmd pc=03004b40 addr=580 val=0x82` (GET_STATUS) followed by 6 zero bytes
- poll becomes `0x10`; status bytes read back `0x82, 0x00, 0x00, 0x00, ...`

So Opera ROM did sel/poll-init, observed poll==0x00 (3 reads), then issued GET_STATUS. RePlay ROM never performed this init sequence and never read poll before first command; it went directly to READ.

### Diff (first differing hardware-observed sequence)

| Point | Opera (fixed BIOS) | RePlay (fixed BIOS) | Classification |
|---|---|---|---|
| First XBUS sel/poll init | w-sel=0, w-poll=0x80, r-poll=0,0,0 (pcs 03004990..03004a00) | none before first command | OBSERVED |
| First command | GET_STATUS 0x82 (pc 03004b40) | READ 10 00:02:0d (pc 03004d08) | OBSERVED |
| ROM data struct 0x5818/0x5819 at decision | not captured on Opera | 0x5818=0, 0x5819=0 (leads to READ path) | OBSERVED (RePlay) / NOT CAPTURED (Opera) |
| Poll before first command | 0x00 observed 3x | no poll read before first READ; first poll seen is 0x10 at frame 48 (response pending) | OBSERVED |

### READ_ID retry (partial)
- RePlay: READ_ID (`83`) sent 15 times consecutively (packets #50-#64, frames 212-213). Opera: once (packet #65). Not further unwound this iteration (needs response-byte diff for first READ_ID exchange on both).

### Verdict
- OBSERVED: RePlay ROM skips the entire early sel/poll-init/GET_STATUS path that Opera takes and goes straight to READ. This is upstream of packet-#0 and explains packet-#0.
- INFERRED: ROM chooses path based on BIOS state (0x5818 struct) / earlier hardware-visible condition; the missing init suggests RePlay presented a different initial CDROM/XBUS state so ROM bypassed init.
- NOT PROVEN: the exact hardware-observed input that caused ROM to bypass init (candidate: initial poll/register state, device present/ready, reset/power-on behavior, or a BIOS variable set earlier from a different CDROM status). No emulator fix applied.
- UNKNOWN: Opera-side 0x5818 struct values and the exact ROM branch that gates the init path.

### Next precise point
1. Trace RePlay from reset to the ROM branch that decides "do init (03004990 path) vs skip to READ path" — identify the gating value (RAM struct or MMIO read).
2. Capture same branch on Opera (/tmp harness build, PC/register trace) and diff the gating input.
3. Map gating input to CDROM/XBUS initial state in cdrom.rs/bus.rs/clio.rs; fix only if proven.

## Iteration 5 (supervisor follow-up: pre-queued response / ROM gate)

### Code-verified initial state (OBSERVED)
- `Cdrom::new()` / `reset()`: `poll=0x0F` (bits 0-2 + reset bit3), `response` empty, `selected=0`, `status=0`. Verified by source and by temp unit check (`poll=0x0f response_len=0 selected=0`).

### RePlay early MMIO (OBSERVED, fixed BIOS, MEDIA-B-D1)
- No MMIO writes of any kind before frame 48. No MMIO writes to 0x03400500-0x034005FF before frame 48.
- Frame 48 first XBUS accesses: `r-poll 0x3400540 = 0x10` (pc 3004d80), then `r-status 0x580 = 0x10`, `r-status 0x580 = 0xe3`, then poll returns 0; then ROM writes READ `10 00 02 0d 00 00 01`.
- So a 2-byte response (`10 e3`, READ-response shape) was already pending at frame 48 with no preceding guest command write and no preceding poll/sel writes.

### Contradiction / unresolved (OBSERVED)
- Pending response implies `poll_value()` should include POLL_RESPONSE (0x10). With init poll latch 0x0F that would read as 0x1F, but observed read was 0x10 (low nibble 0). No poll write occurred before frame 212. This means either poll latch was not 0x0F at frame 48 despite init/reset code, or another state change occurred via a path not visible as MMIO poll write. Not resolved.

### ROM gate (OBSERVED, RePlay)
- 0x5818 struct: cleared frame 1 (3005034), 0x5819 cleared frame 30 (3004a20), 0x5819 set to 1 frame 31 (3004d00) just before READ.
- ROM 03004c04 (called from 030027a8) reads [0x5818]==0 and [0x5819]==0 and takes READ-build path (03004cd0). Init path (03004990 sel/poll/GET_STATUS) not taken.

### Opera (OBSERVED)
- Early sequence: w-sel 0, w-poll 0x80, r-poll 0,0,0 then GET_STATUS 0x82. No pre-queued response.

### Candidates (not proven)
- Spurious pre-queued READ response (10 e3) present without command write (HYPOTHESIS: queued during boot/disc mount/internal path not captured as MMIO command write; or initial-state artifact). Needs response-push instrumentation.
- Poll latch initial/readback mismatch (0x10 observed vs expected 0x1F if 0x0F latched) — unexplained.
- ROM init-path gate depends on earlier hardware-visible state that differs because of pre-queued response / poll state.

### Verdict
**NOT PROVEN.** Strong evidence of wrong early CDROM state on RePlay (response pending before any command write; ROM skips init path). Exact source of pre-queued response and poll-latch mismatch not identified. No product fix.

## Iteration 6 (bit3-fix negative control / packet-#0 outcome)

### Before/after (OBSERVED)
- BEFORE (pre-b592327 binary, iterations 1/3/4/5): fixed BIOS + MEDIA-B-D1, first XBUS command was READ `10 00 02 0d 00 00 01` (pc 0x3004d08), no sel/poll init, READ_ID retried 15x, then READs then ABORT.
- AFTER (b592327 binary, clean rebuild, instrumentation removed): fixed BIOS + MEDIA-B-D1, first commands are `82 GET_STATUS (03004b3c), 8b, 8d, 8c, 10 READ 00:02:00...` (pc 03004d08 for READs) — matches Opera packet sequence/shape.

This is a direct before/after on the same BIOS+media+worktree with only the bit3-fix delta.

### Why bit3 fix affects early boot (INFERRED, supported)
- Old `rmw_base()` masked poll to `& 0x07`, dropping latched bit3 on any poll subword RMW merge; bus then wrote merged value back via normal `write()` path, clearing bit3 in latch. 
- New `rmw_base()` preserves bit3 (`& 0x0F`) and bus suppresses reset-trigger when written lane did not set bit3.
- This prevents early poll-latch corruption by subword RMW, which changes ROM-visible CDROM/poll state and allows ROM to take Opera-like init path (GET_STATUS first). The exact corrupting RMW site was not isolated by PC in this iteration, but the behavioral before/after is observed.

### SWI result after packet-#0 fix (OBSERVED)
- Fixed BIOS + MEDIA-B-D1, `--break-pc 0x3fa28 --json`, 1500 frames:
  - frame 812, `r[0]=0xD13D1014 r[1]=0x93 r[2]=0x1fd3c0 r[3]=0x26838 r[14]=0x3 r[15]=0x3fa28 cpsr=0x20000010` (usr)
  - same SWI failure signature as before. Packet-#0/command-stream now matches Opera, but SWI 0x10025 blocker remains.

### Verdict
- OBSERVED: b592327 fixes packet-#0 divergence (GET_STATUS first) on fixed BIOS + MEDIA-B-D1.
- OBSERVED: SWI 0x10025 still fails (`0xD13D1014`, frame 812) after that fix.
- INFERRED: packet-#0 divergence was caused by poll bit3 latch loss on subword RMW (consistent with b592327 mechanism and before/after). Exact corrupting write not isolated.
- NOT PROVEN: this was the only cause of early divergence (READ_ID retry / post-SET_MODE ABORT may remain); SWI blocker root cause remains downstream.

## Iteration 7 (post-fix re-diff + trace-contamination correction)

### CRITICAL CORRECTION (OBSERVED)
Iteration 6 claimed b592327 fixed packet-#0 because a 60-frame `trace` run showed GET_STATUS first. This was **not reproducible** and appears contaminated by trace side effects.

Re-runs on same clean b592327 binary, same fixed BIOS + MEDIA-B-D1:
- `trace --frames 60 --event-limit 50000` (no break): first commands `82,8b,8d,8c` (GET_STATUS first) — same as iter6.
- `trace --frames 60 --break-pc 0x2aa5c --event-limit 50000`: first commands `82,8b,8d,8c`.
- `trace --frames 900 --event-limit 500000`: first captured command is READ `10 00:02:1a` (frame 66) — GET_STATUS/early init not present in captured window.
- `trace --frames 900` (default event-limit 65536): first captured commands are READ_ID `83,83,83,83...`
- `debug --frames 200 --break-pc 0x03004d08` (no event tracing): hits 0x03004d08 at frame 31 (READ path) — confirms real execution takes READ path.
- `debug --frames 200 --break-pc 0x03004b40` (no event tracing): does not hit 0x03004b40 in 200 frames.

Conclusion: `trace` command (event tracing enabled) changes execution/command-stream outcome depending on event limit/frame count. The debug (no event tracing) path is consistent with READ-first. Therefore iter6's "packet-#0 fixed" claim is **INVALID (trace artifact)**.

### Post-fix command stream (best-effort, but trace-contaminated)
Because the trace command alters behavior, a trustworthy full command-stream diff cannot be produced from `trace` runs. The debug-command evidence still shows READ-first path (`03004d08` hit frame 31). SWI remains `0xD13D1014` frame 812.

### SWI (OBSERVED, debug command, no event tracing)
Fixed BIOS + MEDIA-B-D1, `debug --frames 1500 --break-pc 0x3fa28`: frame 812, `r[0]=0xD13D1014 r[1]=0x93 r[14]=0x3 r[15]=0x3fa28 cpsr=0x20000010` usr.

### Verdict
- OBSERVED: trace command affects observed command stream (non-reproducible across trace configs).
- OBSERVED: debug (no tracing) still takes READ-first path (03004d08 frame 31).
- REFUTED: iter6 claim that b592327 fixed packet-#0.
- NOT PROVEN: any post-b592327 divergence fix.
- BLOCKER: cannot trust `trace` command command-stream evidence for this issue; need a non-tracing capture method or fix trace determinism.

## Iteration 8 (non-tracing capture attempt / true-baseline gate)

### Non-tracing capture (OBSERVED)
- Attempted post-hoc CDROM event capture via core Machine API example (no debugger, no instruction trace, no event ring start). `cdrom.enable_events()` did not populate `cdrom.events` (events_len=0) though `cdrom_commands` counter incremented (24 commands / 20 sectors / 60 frames) — capture method incomplete.
- Validation baseline (non-tracing debug, fixed BIOS, MEDIA-B-D1): `debug --frames 200 --break-pc 0x03004d08` hits frame 31; `debug --frames 200 --break-pc 0x03004b40` not hit. SWI `debug --frames 1500 --break-pc 0x3fa28` => frame 812 `r0=0xD13D1014` (unchanged).

### True-baseline gate (PARTIAL, non-tracing instruction trace)
- ROM function 0x03002734 (caller of READ-path 0x03004c04 at 0x030027a8) compares BIOS/RAM struct at 0x5000 (r7=0x5000): loads [0x5008]=0x96, [0x5004]=0x4e3c4, compares (r4 < r3 => takes path leading to 03004c04 READ). Also checks [0x5000]==1 and [0x5004] nonzero. This is ROM data-structure gating, not a direct CDROM MMIO poll.
- Full chain from reset to the 0x5000 struct population (who sets 0x5000/0x5004/0x5008 and from what hardware input) not traced.
- 0x5818/0x5819 (iter4) are downstream of this path (0x5819 written frame 31 at 03004d00).

### Verdict
- OBSERVED: true non-tracing baseline takes READ path (03004d08 frame 31), not init path (03004990).
- NOT PROVEN: hardware-observed input causing 0x5000-struct path selection.
- NOT PROVEN: trace-observer effect mechanism (timing/interrupt difference) — only effect observed.

## Iteration 9 (0x5000 writer / pre-queued response read)

### 0x5000 struct writer chain (OBSERVED, non-tracing debug + ROM code trace for understanding)
- Frame 30 pc 0x03003a60: [0x5000]=0x00000000 [0x5004]=0x0004e3c4 [0x5008]=0x00000000 [0x500c]=0x00000000 (partial init).
- Frame 31 pc 0x03004dcc: [0x5000]=0x00000001 [0x5004]=0x0004e3c4 [0x5008]=0x00000096 [0x500c]=0x015a5a5a [0x5010]=0x5a5a0100 ...
- Frame 33 pc 0x03003a58: [0x500c]=0x0f0d0205 [0x5010]=0x00000000 [0x5014]=0x00000001 [0x5018]=0x0000176c.

Gate at 0x03002734 reads [0x5000]==1, [0x5004]==0x4e3c4, [0x5008]==0x96 and takes READ path (03004c04).

### ROM reads pre-queued response (OBSERVED)
- Around the frame-31 decision, ROM code reads a response/status sequence yielding bytes 0x10 and 0xe3 (status byte) and tests status bit 0x10 (DRIVE_STATUS_ERROR). 0xe3 has no error bit -> treated as success/non-error response.
- This is consistent with the pre-queued 2-byte response (`10 e3`) observed at frame 48 drain. The ROM consumes it earlier (frame ~31 window) and sets 0x5000 struct accordingly.

### Still unknown
- Source of the pre-queued `10 e3` response (no MMIO command write before frame 48). Needs instrumented push_response/write_command/reset/disc-load path with non-perturbing logging.
- Why poll readback was 0x10 (not 0x1F) at frame 48 despite init poll=0x0F.
- Opera 0x5000 struct values/gate outcome not captured this iteration.

### Verdict
NOT PROVEN. Evidence points to a spurious pre-queued READ response present at boot being consumed by ROM, steering 0x5000 struct to READ path.

## Iteration 10 (origin trace / observer-effect confirmation)

### Env-gated in-core trace (temporary, removed before commit)
Instrumented push_response/write_command/reset/notify_disc_change/write_poll and first poll read (CDROM_TRACE env var). Validated non-perturbation by SWI outcome.

### Results (OBSERVED)
- **CDROM_TRACE=OFF (env unset), debug, fixed BIOS+MEDIA-B-D1:** SWI frame 812 `r0=0xD13D1014` (unchanged). Debug gate remains READ path (03004d08 frame 31).
- **CDROM_TRACE=ON (env set), debug, same run:** ROM takes INIT path. Sequence: `new poll=0x0f` -> `write_poll 0x80` (poll_before 0x0f) -> `first_poll_read poll_latch=0x00 poll_value=0x00 resp=[] last_cmd=0x00` -> GET_STATUS(82) response pushed -> READ_DISC_INFO(8b) -> 8d -> 8c -> READs... No pre-queued response. No mystery 10 e3.

### Conclusion (OBSERVED/INFERRED)
- The pre-queued `10 e3` response seen in READ-path runs is a consequence of ROM taking READ path (ROM consumes/produces state differently), not an in-core spontaneous seeding. No push_response/reset/notify_disc_change occurred before the first poll read in either mode.
- Observer effect confirmed: even env-gated eprintln instrumentation flips ROM gate (READ path -> INIT path) while leaving SWI failure unchanged in the tested case.
- True root cause remains timing-dependent ROM gate (0x5000 struct / earlier poll-wait) under non-tracing execution. Exact waited-for event (CD interrupt, VBlank, timer, poll status timing) not identified.

### Verdict
NOT PROVEN for emulator defect. Timing-gate hypothesis strengthened (observer effect is direct evidence). No product fix.
