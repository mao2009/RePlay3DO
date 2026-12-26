# Phase 2 Round 23 — Lane A ledger (ControlPort 0x10025 blocker: normal-vs-failing compare)

Model: `iceman-contributor-free` (worker A). Base: `64f1ca004fdd00e7c2c160765147f486262b6258`
(`phase2/r23-a-boot`). No other RePlay worktree, main checkout, or remote touched.

## Scope / constraint

Goal was to resolve the post-R22 ControlPort/SWI 0x10025 blocker (`0xD13D1014`) with normal-vs-
failing comparison (Opera normal vs RePlay failing), same BIOS+MEDIA-B-D1. No BIOS-address
hardcode, no type forcing, no SWI return faking, no guest-RAM forced writes, no media-specific
hacks, no Opera code porting. Time-boxed (~45 min work).

## Conditions / inputs (FACT)

| Item | Value |
|---|---|
| Pinned BIOS (RePlay, confirmed present) | `oss-3do-bios` pinned (`22a16ce7...`), 1048576 bytes (local path outside repo; not printed) |
| Fixed BIOS (Opera compare) | `oss-3do-bios` fixed (`1f296771...`), 1048576 bytes (local path outside repo; not printed) |
| Disc | MEDIA-B-D1 (owner-managed local pairing; real name/path withheld from repo artifacts) |
| NVRAM | no NVRAM file passed (fresh / zeroed image) |
| RePlay3DO | release `replay3do` built from this worktree (`cargo build -p replay3do-cli --release`) |
| Opera reference | a local Opera compare workspace (path withheld) `dev/replay3do-trace` @ `a2a5859` (read-only reference; local trace instrumentation added then reverted; not pushed/committed) |

Note: fixed BIOS (`1f296771`) was not found in the usual local Opera/libretro checkouts or the local verify workspace; it was
found in the ledger-referenced Opera compare workspace (local compare workspace, path withheld, not committed). Pinned BIOS stalls pre-disc on Opera (R21 BLOCKED_BASELINE), so Opera normal
comparison used fixed BIOS (same condition as R21/R22). RePlay failure was reproduced on pinned
BIOS (same as R22 §6).

## Reproduction (FACT)

RePlay pinned BIOS + MEDIA-B-D1, fresh NVRAM, 1500 frames, `--break-pc 0x3fa28 --json` (raw JSON
schema inspected: `registers.r[]` array, not `registers.r0`):

- stop: breakpoint @ `0x3fa28`, frame 929
- `registers.r[0]=0xD13D1014`, `r[1]=0x93`, `r[2]=0x1fd3c0`, `r[3]=0x26838`, `r[14](lr)=0x3`, `r[15](pc)=0x3fa28`, `cpsr=0x20000010` (usr)

This matches R22 §6 (not a success; the earlier R22 §5 `r0=0` claim was a JSON parsing error).

## Evidence: ControlPort type source (RePlay, pinned BIOS)

### 0x329a8 type-commit path (frame 336, breakpoint)

FACT (`--break-pc 0x329a8 --write-trace 0x001fd5f0-0x001fd700 --dump-addr 0x1fd520 --dump-len 512`):

- `r0(item)=0x001fd5f0 r1=0x00000000 r2=0x0000000a r3=0x00000000 r14(lr)=0x00000001 r15(pc)=0x000329a8 cpsr=0x93` (SVC, IRQ/FIQ masked)
- Item `0x1fd5f0` +0x98=context `0x001fd520`, +0x10c=`0x00000000`, +0x10e(type)=`0x00`, +0x101=`0x00` at breakpoint (cleared by 0x3299c before 0x329a8 executed), +0xf3(source for r2=0xa)=`0x00`.
- Context `0x1fd520`: +0x44 backptr=`0x001fd5f0`, name `"ControlPort"`, +0x34..+0x37=`03 02 00 00` (selector byte at +0x36 = 0x00), +0x4c=`0x001fd6e0` (dest=item+0xf0), +0x50=`0x00000020`, +0x54=`0x0000000a` (bytes copied), +0x58=`0x00000001`, +0x5c=`0x00000000`.

Code (disassembled from live RAM dump at breakpoint):
- `0x328d8`: loads context `[item+0x98]`, reads `r2=[context+0x54]`, then computes a validation byte from table A (`item[r2+0xcf]`) or table B (`item[r2+0xef]`) depending on `item+0x101`, then dispatches on `item+0xfe`.
- case 1, `item+0x101!=0`: clears +0x101, loads type source `r1=[item + r2 + 0xe9]`, stores to `item+0x10e` (0x329a8). This is the type-commit.
- case 1, `item+0x101==0`: stores r1->+0x109 and r2->+0x10a (0x329b4 path).

For this hit: `item+0xfe==1`, `item+0x101==1` (at 0x3290c), `r2=0xa`, so source = `item[0xa+0xe9]=item[0xf3]=0x00` => type committed as 0.

### Source bytes are written by XBUS PIO copy (FACT)

Write-trace on `0x001fd5f0-0x001fd700` up to 0x329a8 hit shows:
- frame 330 init: `0x32b34` sets +0xfc=0x0a, +0xfd=0x06, +0xfe=2, +0x100=1, +0x101=1, +0x102=2, +0x105=1, +0x110=0x26; `0x32bcc` sets +0x98=context.
- frame 336: `0x2a9cc` (same PC, loop) writes 10 bytes to +0xf0..+0xf9: `82 00 00 00 00 00 00 00 00 e3` (lr=0x2a9cc). This includes +0xf3=`0x00` (type source) and +0xf9=`0xe3`.
- `0x2a9f4` wrote context+0x54=`0x0a` (count of bytes copied). `0x2b80c` wrote +0xd0=`0x10`; `0x31460` wrote +0xc8=`0x82`.

The 0x2a984 copy routine (disassembled): selects XBUS device via selector `[ctx+0x36]` (0x2a288 writes selector table entry to `0x03400500`, reads status from `0x03400540`), reads bytes from `0x03400580` (0x2a948) while poll bit 0x10 is set, stores to `[ctx+0x4c]`. For this copy: selector=0, dest=item+0xf0, count requested=0x20, copied=0x0a, no error (+0x5c=0).

Conclusion (FACT): the committed type byte 0 comes from byte 3 of a 10-byte XBUS PIO response
(selector 0) copied by 0x2a984. It is not "never written"; it is actively written as 0.

## Evidence: Opera normal comparison (fixed BIOS, same MEDIA-B-D1)

Opera `dev/replay3do-trace` @ `a2a5859` instrumented locally (env-gated PC trace for
0x2a984/0x2a9cc/0x2a9f4/0x328d8/0x3298c/0x329a8/0x329b4/0x32384/0x3fa28; source reverted after
run). 1000 frames, fixed BIOS (`1f296771`), same MEDIA-B-D1, zeroed NVRAM.

FACT (Opera trace):
- 0x2a984 copy for ControlPort context (selector 0, dest=item+0xf0, count=0x20): copied 10 bytes
  `82 00 00 00 00 00 00 00 00 e3` (identical to RePlay). +54 became 0x0a.
- 0x329a8 type commit: `item=0x001fe230 r1=0x00000000 r2=0x0000000a lr=00000001 cpsr=00000093`,
  context `001fe160` +34=`03020000` +4c=`001fe320` +50=`00000020` +54=`0000000a` +58=`00000001`
  +5c=`00000000`, item FE=00 101=00 10C=00000000 10E=00 F0=`820000000000000000e3`.
  => committed type is 0x00, same as RePlay.
- 0x32384: **0 hits** in 1000 frames.
- 0x3fa28: 7 hits observed, all `r0=0x00000000` (success), e.g. first
  `r0=00000000 r1=00000093 lr=00000003 cpsr=20000010`.

## Evidence: why RePlay fails (divergence after identical type commit)

FACT (RePlay pinned BIOS):
- 0x32384 called at frame 929: `item(r0)=0x001fd5f0 type@+0x10e=0x00 r1=0x001f2990 r2=0x00000000 lr=0x00032828` (matches R22 §6). 0x32384 rejects type 0 (default branch -> stores error to [r1+0x5c], literal D13D1014 path).
- 0x32818..0x32824 calls 0x32384 only when `item+0x109` bit 0x10 is set.
- `item+0x109` writes (0x001fd6f9, 0..1000f): set to `0xe3` by 0x329b4 (frame 336-337, normal case1 store), then `0x33054` sets it to `0x10` at frame 629 and frame 929 (lr=0x5), then 0x329b4 sets back to `0xe3`.

FACT (0x33054 mechanism, frame 629 watchpoint+instruction trace):
- 0x32e9c loads `r2=[context+0x54]` (context 0x1fd520) and passes item 0x1fd5f0 to 0x32fc4/0x33038 path.
- 0x33038 case (`item+0xfd==1`): computes r0 = `0x10` when `r2<=0`, else `item[r2+0xcf]`; if bit 0x10 set, stores r0 to `item+0x109` and stores r3 to `[r4+0x14]`.
- At frame 629: `r2=0x00000000` => r0 forced to 0x10 => `STRBNE r0,[r1,#0x109]` writes 0x10 (bit 0x10 set). PC 0x33054, cpsr 0x200000d3.
- At frame 336 0x33054 was also reached but with r2=0xa and `item[0xd9]=0x00` => bit 0x10 not set (no write).

FACT (why r2==0 at frame 629):
- context+0x54 is cleared to 0 by 0x1bb0c, set to 1 by 0x2b824, cleared to 0 by 0x1bb0c, then set to N by 0x2a9f4 when the copy completes. 0x32e9c ran in the window after clear and before 0x2a9f4 completed (frame 629).

FACT (copy count divergence, same selector 0 / same context / same code path):
- RePlay 0x2a9f4 counts for context 0x1fd520: `0xa,4,2,8,0xa,8,8,2,2,2,2,2,2,2,2,2,2,2,2,2,2,0x1f,0x1f,2,2,2,2,2,2,2,2,2,2,2,2,...` (0x1f at frame 629).
- Opera 0x2a9f4 counts for equivalent context: `0xa,4,2,8,0xa,8,8,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,...` (no 0x1f observed in 1000 frames).
- RePlay frame 629 copy (count 0x1f, dest=item+0xd0): bytes `08 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 e3` (31 bytes). First copy (count 0xa) was identical on both.

## Classification

- OBSERVED: 0x3fa28 returns `r0=0xD13D1014` on RePlay pinned (frame 929). 0x3fa28 returns `r0=0` on Opera fixed (all observed hits). 0x32384 never hit on Opera (1000f) but hit on RePlay (frame 929).
- OBSERVED: ControlPort type-commit source byte is 0 on BOTH RePlay and Opera; committed type is 0 on BOTH. The 10-byte first copy is identical on BOTH.
- OBSERVED: RePlay 0x32e9c reads `context+0x54==0` at frame 629 and 0x33054 sets `item+0x109` bit 0x10, causing 0x32384 rejection.
- OBSERVED: RePlay gets a 31-byte XBUS PIO copy (selector 0, dest item+0xd0) at frame 629; Opera gets 2 bytes at the equivalent point. This is the first observed data divergence in this path.
- INFERRED: the larger/longer 31-byte copy window exposes the transient `context+0x54==0` window to 0x32e9c, while Opera's 2-byte copy does not (timing/race window). Not directly proven because 0x32e9c/0x33054 were not traced on Opera.
- UNKNOWN (root cause): why RePlay's XBUS/CDROM PIO returns 31 bytes here while Opera returns 2 bytes (CDROM response FIFO / poll status / device-selection state difference). No proven emulator defect isolated to a specific register/field.
- REFUTED: "source byte at item+0xf3 is 0 => missing type source / bad ControlPort init" as the root cause. It is 0 on normal Opera too.

## Root-cause verdict

NOT PROVEN to an emulator-side fix point. Strongest new evidence is the normal-vs-failing
divergence: identical ControlPort type commit (type 0) on both, but RePlay later receives a 31-byte
XBUS PIO response (selector 0, drive response FIFO path) where Opera receives 2 bytes; RePlay then
hits the 0x32e9c/0x33054 `r2==0` window and 0x32384 rejects type 0. The XBUS/CDROM response
content/length difference is the best next emulator-boundary suspect, but the specific wrong
register/FIFO/poll behavior is not yet isolated.

## Fix

None (no proven emulator defect; no speculative fix). No product code changed.

## Validation

- `cargo test -p replay3do-core --lib nvram -- --nocapture` => 12 passed, 0 failed (no code change; baseline sanity).
- No product code changed; no new tests added.

## Boot verification (this round)

| BIOS | Media | Frames | 0x3fa28 r0 | Stop/PC |
|---|---|---:|---:|---:|
| pinned `22a16ce7...` | MEDIA-B-D1 | 1500 | `0xD13D1014` (frame 929) | not advanced past known idle/error path (not fully characterized this run) |

Not run this round: fixed BIOS RePlay (R22 already showed same failure), long boot past 1500,
Operator idle exit/S6/title (blocked by same SWI 0x10025 failure).

## Next precise observation point

1. On RePlay (pinned): break/log 0x2a984 for the frame-629 copy (context 0x1fd520, dest 0x1fd6c0, count becomes 0x1f) and capture 0x03400540 poll values + 0x03400580 bytes read per iteration (or instrument cdrom response FIFO state) to identify why 31 bytes are available.
2. On Opera (fixed, local instrument): capture the same 0x2a984 call's poll/byte sequence and response length for the equivalent context/copy (the one that returns 2 bytes) to compare.
3. Map the differing 31-byte vs 2-byte payload to a specific CDROM/XBUS response/command state (`response` FIFO contents, `poll_value`, selected device, controller/drive state) and prove which side diverges from hardware-expected behavior.
4. Only after (3) proves an emulator-side defect, apply a minimal fix in the CDROM/XBUS path and re-run the 0x3fa28/boot checks.

## Files changed

- `docs/phase2-r23-a-ledger.md` (this ledger)

## Iteration 2 (follow-up): XBUS PIO 31-byte vs 2-byte source

### RePlay (pinned BIOS, MEDIA-B-D1)

FACT (watchpoint `0x001fd574:w=0x1f` / 0x2a9f4): frame 629, `r4=0x1f` bytes copied, `r3=ctx+0x54 (0x001fd574)`, `r7(dest_end)=0x001fd6df` => dest start `0x001fd6c0` (item+0xd0), ctx=`0x001fd520`, selector path same (drive selected, 0x580 status FIFO read, poll bit 0x10).
FACT (item+0xd0 dump at that point): 31 bytes `08 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 e3`.
FACT (cdrom.rs): this is exactly `CMD_ABORT` (0x08) response layout from `execute_abort()` with `ABORT_FLUSH_RESPONSE_LEN=31` (`[0x08, 0...0, drive_status]`, last byte drive_status=0xe3).
FACT (cd_trace, RePlay, around frame 629): `command_byte` command=8 then `abort` event at frame 629 (pc 0x2aa2c, svc); command 9 (`SET_MODE`) follows at frame 630. So the 31-byte payload is a real queued ABORT response.
FACT (poll/read semantics): 0x2a288 reads 0x03400540 (poll); drive-selected `poll_value()` sets `POLL_RESPONSE` (bit 0x10) when `!response.is_empty() && !transfer_active()` (`cdrom.rs`). 0x2a948 reads 0x03400580 => `read_status_byte()` pops one response FIFO byte for drive-selected. Behavior is consistent with code: 31-byte response => 31 POLL_RESPONSE-gated byte reads.

### Opera (fixed BIOS, same MEDIA-B-D1, local env-gated trace, source reverted)

FACT (R23_TYPE trace, same 0x2a984 copy path): copy counts for equivalent context were `10,4,2,8,10,8,8,2,2,...,2` (no 31-byte copy observed in 1000f). The 2-byte copies in that tail were `09 e3` (SET_MODE response, opcode 0x09) repeated many times; the earlier 10-byte copy was identical (`82 00 00 00 00 00 00 00 00 e3`, READ_ID-style).

### First divergence / root-cause status (updated)

OBSERVED: RePlay drains a 31-byte ABORT response at frame 629; Opera drains 2-byte SET_MODE responses at the equivalent point. The ABORT response is genuine per RePlay CDROM code, but its presence/length creates a long POLL_RESPONSE window so 0x32e9c observes `context+0x54==0` and 0x33054 sets `item+0x109` bit 0x10.
INFERRED: on Opera the 2-byte response closes the window before 0x32e9c reads r2==0 (not directly traced).
UNKNOWN / NOT PROVEN (emulator defect): why RePlay receives/issues an ABORT at this point while Opera does not (command-sequencing/timing difference), or whether ABORT is expected but the transient `r2==0` handling/race exposure is the real incompatibility. No specific wrong CDROM/XBUS register/FIFO field isolated for a safe minimal fix.
REFUTED: bad poll/FIFO pop semantics as an obvious cause (code matches observed 31-byte drain).
REFUTED: type-source-zero as cause (iteration 1).

No product fix applied (defect not proven). SWI 0x10025 still `r0=0xD13D1014` (frame 929, pinned BIOS, raw JSON schema-checked) as in iteration 1.

## Iteration 3 (same-BIOS control, command-stream comparison)

### Same-BIOS control (methodology fix)

FACT (RePlay + fixed BIOS `1f296771...`, same MEDIA-B-D1, fresh NVRAM):
- `--watch 0x001fd574-0x001fd577:w=0x1f` => frame 512, `pc=0x2a9f8 r4=0x1f r3=0x001fd574 r7(end)=0x001fd6df ctx=0x001fd520` (same context/item/dest as pinned). 31-byte ABORT-sized copy confirmed.
- `--break-pc 0x3fa28 --json` (schema-inspected `registers.r[0]`) => frame 812, `r0=0xD13D1014 r1=0x93 lr=0x3 pc=0x3fa28 cpsr=0x20000010` (FAIL, unchanged).
- cd_trace (fixed BIOS): `command_byte` command=8 then `abort` event at frame 512 (pc 0x2aa2c, svc); `command 9 (SET_MODE)` full 7-byte packet follows at frame 513 (pc 0x2aa14 path). Same ABORT pattern as pinned (pinned was frame 629).

FACT (Opera + fixed BIOS, same MEDIA-B-D1): 2-byte `09 e3` (SET_MODE) responses in equivalent window; no 31-byte copy observed; 0x3fa28 r0=0 on all observed hits (iteration 1/2).

Conclusion (OBSERVED): divergence is NOT BIOS-version-specific. RePlay+fixed reproduces the same ABORT(31-byte) response / same SWI failure; same-BIOS comparison is valid.

### ABORT source (code-level)

FACT (RePlay cdrom.rs): `write_command()` executes ABORT immediately when first packet byte is 0x08 (`execute_immediate_abort()` -> `execute_abort()` builds 31-byte `[0x08, 0x00...0x00, drive_status]`, `ABORT_FLUSH_RESPONSE_LEN=31`) and clears response FIFO before pushing.
FACT (Opera cdrom reference, read-only): `opera_cdrom_send_cmd()` also triggers on `(cd_->cmd_idx >= 7) || (cd_->cmd[0] == 0x08)` and `cdrom_cmd_abort()` builds padded tagged ABORT response (`CDROM_ABORT_FLUSH_STATUS_LEN`). Immediate-ABORT behavior is consistent.

OBSERVED: the 31-byte response is therefore an expected ABORT response shape for command 0x08 (not a FIFO-pop/poll bit bug).
UNKNOWN / NOT PROVEN (remaining root cause): why the guest issues command byte 0x08 at frame 512 (fixed) / 629 (pinned) on RePlay but follows the SET_MODE (0x09) path on Opera. Candidate hypotheses (not falsified/proven): (a) guest reads differing poll/status bit (transfer_active/response-pending/ready) and branches to ABORT; (b) guest reads differing response byte and retries with ABORT; (c) guest poll timeout due to response timing difference. The ABORT byte was observed at 0x2aa2c (XBUS 0x580 command write path), but the guest decision branch before it was not isolated.
NOT PROVEN: no specific emulator-side wrong register/FIFO/poll/command-state behavior isolated for a safe minimal fix.

No product fix applied. SWI 0x10025 still `r0=0xD13D1014` (fixed BIOS frame 812, pinned BIOS frame 929; raw JSON schema-inspected).

## Iteration 4 (guest decision branch before ABORT)

### RePlay+fixed BIOS (frame 512, same context 0x001fd520 / item 0x001fd5f0)

FACT (watch 0x03400580:w=0x8 first hit was frame 41 ROM pc 0x03004d18; break at 0x2aa5c caught frame 512): ABORT byte write at `pc=0x2aa5c` (generic 0x2aa00 byte loop, count!=7 path), `r3=0x08 r0(src)=0x001fd6b8(item+0xc8) r1(remain)=0 r9(count)=1 lr=0x2aaf0 cpsr=0x200000d3`.
FACT (instruction trace tail): 0x2aa70 (drain-then-send) called from 0x2b794 (`lr=0x2b798`), which is 0x2b738 handler case 3 (dispatch at 0x2bc1c `LDR pc,[r1,r5,lsl#2]` with r5=3). 0x2b738: loaded selector `ctx+0x36==0`, table[0]=`0x001fe830`, cleared `ctx+0x58` bit2, did SWI via 0x349e4/0x28170, then called 0x2aa70(ctx, table[0]).
FACT (0x2aa70 behavior): selected device via 0x500/0x540, drained response FIFO while POLL_RESPONSE(0x10) set (loop: 0x2a288 check -> 0x2a948 read byte -> 0x2a288 check), then sent command from `ctx+0x44=0x001fd6b8` count `ctx+0x48=1`. Drain observed bytes read: `0x10` then `0xe3` (two bytes) before drain ended (POLL_RESPONSE cleared) and ABORT 0x08 was sent.
FACT (context/command setup at send time): `ctx+0x44=0x001fd6b8` (item+0xc8), `ctx+0x48=1`, byte at item+0xc8 = `0x08`.

### Interpretation

OBSERVED: guest explicitly prepared and sent 1-byte ABORT (0x08) through the normal 0x2aa70 drain-then-send path; this is not an accidental FIFO desync in the send loop.
OBSERVED: before ABORT, guest drained 2 response bytes (`0x10`, `0xe3`) from status FIFO. This matches a 2-byte response (e.g. SET_MODE/other tagged status ending `... 0xe3`) being consumed, after which guest chose to send ABORT.
UNKNOWN / NOT PROVEN: the guest decision logic that selected handler case 3 / prepared ABORT after draining those bytes (upstream of 0x2b738) was not isolated; no differing emulator-produced poll/response value was proven as the cause (the drained bytes looked like a normal 2-byte response). Candidate remains timing/command-sequencing/state divergence causing guest to enter ABORT path.
HYPOTHESIS: the drained 2-byte response content/meaning may differ from what guest expected (driving ABORT), but no Opera-side equivalent drain/branch capture was completed in this iteration.

No product fix applied. SWI 0x10025 still fails (fixed 812 / pinned 929, D13D1014, raw schema-checked).
