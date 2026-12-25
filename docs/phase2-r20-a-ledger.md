# Phase 2 Round 20 — Lane A ledger (boot blocker: 0x211a8/0x22c90 experiment + causal trace)

Model: `iceman-contributor-free` (worker A). Base: `0b2e85166b06b09004343964e395898d3b416c5b`,
worktree `/tmp/r19s19/a20-boot`, branch `phase2/r20-a-boot`. No other worktree, PR19, or PR20-B touched.

## Inputs and provenance

| Item | Identity |
|---|---|
| Pinned BIOS | `oss-3do-bios` (`22a16ce7...`), `/home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin` (local) |
| Disc (local reproduction) | MEDIA-B-D1 (owner-managed local pairing; real name/path withheld from repo artifacts). MEDIA-A-D1 not runnable locally in this round. |
| 5DO reference | 1.27.0 PC/CPSR/INSN trace `$HOME/work/r26-run/5do_stop32824.txt` (same pinned BIOS + MEDIA-B-D1 pairing). No GPRs in trace. |
| RePlay3DO | release `replay3do` built from this worktree (`cargo build -p replay3do-cli --release`) |
| Kernel RAM image | `$HOME/r20-artifacts/ram-340.bin` (BE, 3 MiB), disassembled with `scripts/arm-disasm.py` |

R19A §4 experiment executed on RePlay3DO side (local MEDIA-B-D1). 5DO GPR-annotated breakpoint was NOT_RUN (no FiveDo CLI binary found under `~/work/5do-opera-compare` or r26-run notes); 5DO side is limited to existing `5do_stop32824.txt` PC/CPSR/INSN evidence.

## 1. Experiment executed (R19A §4, RePlay3DO)

Command shape (R19A §4; anonymized disc label):

```sh
replay3do trace \
  --bios <oss-3do-bios sha256 22a16ce7...> --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x211a8 \
  --instructions /tmp/r20a-211a8.txt --instruction-limit 200000 \
  --instruction-byte-limit 268435456 \
  --events /tmp/r20a-211a8.jsonl --event-limit 200000 \
  --filter breakpoint,swi_call,swi_return,exception,exception_return,mode_change,fiq,timer,memory_write \
  --write-trace 0x1ff840-0x1ff87f --write-trace 0x1feee0-0x1feeff \
  --dump-addr 0x1ff840 --dump-len 64 \
  --json
```

Note: filter used `memory_write` (actual event kind name) instead of R19A's `write` so write-trace events are retained.

### 1.1 Breakpoint at 0x211a8 (before tail-call to 0x22c90)

FACT (RePlay3DO, frame 332, PC=0x000211a8, svc, breakpoint):

| Address | Field | Value (measured) |
|---|---:|---:|
| `0x1ff840+0x30` | TCB pending | `0x00000000` |
| `0x1ff840+0x34` | TCB wait mask | `0x00000008` |
| `0x1ff840+0x38` | TCB signal-accept/field | `0x000003ff` |
| `0x1ff840+0x3c` | TCB field | `0x00037770` |
| `0x1ff840+0x00` | port/link | `0x001fedE0` |
| `0x1ff840+0x18` | task id | `0x0000001a` |
| `0x1ff840+0x28` | field | `0x001f2760` |
| `0x1ff840+0x2c` | field | `0x00000026` |
| `r0/r1 @0x211a8` | AddWaitSignal args | `r0=0x001ff840` (TCB), `r1=0x00000100` (signal) |

This matches R19A §2/§4.

### 1.2 After 0x22c90 waitmask write (same run, write-trace)

FACT (memory_write events, TCB 0x1ff840-0x1ff87f):

- frame 332, `pc=0x22cd4`, `addr=0x1ff874` (+0x34 waitmask): `0x8 -> 0x108` (seq 318686). This is `0x22cd4 STR r0,[r4,#0x34]` in AddWaitSignal (`0x22c90`).
- No write to pending `+0x30` (`0x1ff870`) at this point.
- `0x22c90` then takes the `BEQ 0x22d44` path because `TCB+0x0b` bit 0x2 is clear (`+0x0b=0xb9` before/around this window; TST #2 is zero) and returns 0 (`MOV r0,#0; LDMDB r11,{r4-r6,r11,sp,pc}` at `0x22d4c/0x22d50`). It does **not** suspend inside `0x22c90`.

Conclusion (FACT): before 0x22c90 pending=0, waitmask=0x8; after 0x22c90 waitmask=0x108, pending still 0; 0x22c90 returns 0.

### 1.3 0x25924 / 0x25934 / 0x25948 / 0x25a38 reachability

FACT (targeted breakpoint runs, same BIOS+MEDIA-B-D1):

| Breakpoint run | First hit | Frame | Key registers/state |
|---|---:|---:|---|
| `--break-pc 0x25924 --break-pc 0x25948 --break-pc 0x25a38` | `0x25924` | 332 | `r0=0x00000000`, `r5=0x0000001b` (old port id), `r6=0x4a`, `r7=0x4b`, `r8=0x1f1d50`, `lr=0x22d4c` |
| `--break-pc 0x25934 --break-pc 0x25948 --break-pc 0x25a38` | `0x25934` | 332 | `r0=0x4a`, `r1=0x4b` (about to `BL 0x2187c`) |
| `--break-pc 0x25a38 --break-pc 0x25948` | `0x25a38` | 929 | `r0=0xD13D1014`, `r7=0x00000104`, `pc=0x25a38` |

FACT: 0x25924 IS reached (0x20fb4 returned 0). 0x25934 IS reached. 0x25948 is NOT reached before 0x25a38 (frame 929).

This refines R19A §2: R19A stated "0x25934/0x25948 ... never reached"; measured here, 0x25934 is reached, 0x25948 is not.

### 1.4 Why 0x25948 is skipped (message status)

FACT (break at 0x25938, frame 929, msg item `0x1f1d50`):

- `0x25938 LDR r5,[r8,#0x28]` reads message status; `r8=0x1f1d50`, `[0x1f1d50+0x28]=0xD13D1014`.
- `0x2593c CMP r5,#0; 0x25940 BLT 0x25954` takes the negative path, skipping `0x25948` memcpy and returning `r5=0xD13D1014` via `0x25954/0x25970/0x25984/0x25988`.

Memory dump at 0x1f1d50 (frame 929, 0x25938): `+0x28=0xD13D1014`, `+0x0b=0xb8` (flags byte), `+0x18=0x0000004b`, `+0x1c=0x00000049`, `+0x24=0x0000004a`, `+0x34=0x00000049`.

## 2. Who writes 0xD13D1014 / resumes the task (frame 929)

FACT (write-trace 0x1f1d50-0x1f1d90 + instruction trace):

- frame 929, `pc=0x21258` (`STR r0,[r4,#0x28]!`) writes `0xD13D1014` to `0x1f1d78` (`msg+0x28`), old value `0x0`. `r0=0xD13D1014` was loaded from stack `[r11-0x2c]` at `0x21254`.
- Same path: `0x2120c` sets msg+0xb `0xb8->0xbb`, `0x21248` clears +0x30, `0x21250` stores +0x34, then `0x2126c B 0x22c90` signals the waiter.
- Caller chain (instruction trace): kernel dispatch `0x18524` (`LDR pc,[r9,r11,lsl #2]`) -> `0x21270` (r0=msg id `0x4b`, r1=`0xD13D1014`) -> `0x212cc` checks/validates and sees `0x1fe24` return 1 -> tail-calls `0x211b0(msg=0x1f1d50,status=0xD13D1014)` -> writes status and signals.

FACT (SWI origin of D13D1014):
- SWI `0x10012` (ReplyMsg/CompleteMsg) executed from module code `pc=0x33e24` (`EF010012`) at frame 929.
- Registers at SWI: `r0=0x0000004b` (message id), `r1=0xD13D1014` (status), `r2=0`, `r3=0`, `lr=0x33e28`, `r5=0xD13D1014`.
- The module path: `0x33c60 BL 0x343a4` returned `r0=0xD13D1014` (frame 929, `0x33c64 MOVS r5,r0` negative), then took `BMI 0x33df0` -> cleanup -> `0x33e24 SWI 0x10012` replying with `r5=D13D1014`.

FACT (resume): at frame 929 the 0x2597c continuation runs (`0x2597c B 0x25984; 0x25984 MOV r0,r5; 0x25988 LDMDB r11,{r4-r8,r11,sp,pc}`) with `r5=0xD13D1014`, returning to `0x25a38` (`r0=D13D1014`). The 0xD13D1014 was carried in the saved frame's r5 (set by 0x25970/0x25954 error path when msg+0x28 was negative).

FACT (signal delivery / TCB): write-trace shows 0x8 is delivered/cleared and re-added multiple times (0x22af8/0x22b0c/0x22cd4/0x22b38 sequence). `0x100` is never cleared from waitmask. Final observed TCB state at 0x25a38 (frame 929): `pending=0x0000000c`, `waitmask=0x00000100`, `+0x38=0x000003ff`.

## 3. 5DO comparison (existing trace only)

| Point | RePlay3DO (measured) | 5DO `5do_stop32824.txt` (observed / unobservable) |
|---|---|---|
| `0x211a8` TCB pending/waitmask | pending `0x0`, waitmask `0x8` (frame 332) | UNOBSERVABLE (no GPR/RAM at this PC in trace) |
| `0x22c90` return to `0x25924` | reaches `0x25924` with `r0=0` (frame 332) | reaches `0x25924` with `r0=0` after `0x22d4c MOV r0,#0; 0x22d50 return` (lines ~225100-225102) |
| `0x25934` dispatch | reached (frame 332) | reached (line 225106 calls `0x2187c`) |
| `0x25948` memcpy/dispatch | NOT reached (msg+0x28 negative) | NOT OBSERVED in trace (no `00025948` line found by grep); cannot prove reached/not reached without fuller trace/GPRs |
| `0x25a38` error return | reached frame 929 with `r0=0xD13D1014` | UNOBSERVABLE in this trace |
| `0x22ab0` SendSignal(0x100) to TCB 0x1ff840 | not observed; 0x100 never clears waitmask | `0x22ab0` appears many times, but no GPRs so target/signal unobservable |
| 5DO GPR-annotated breakpoint at 0x211a8 | N/A | NOT_RUN (no FiveDo CLI binary available locally) |

## 4. First divergence / remaining gap

FACTUAL refinement over R19A:
- `0x22c90` (AddWaitSignal) behaves as expected for this call: it ORs waitmask to `0x108` and returns 0. It is not the first bad state.
- `0x25924/0x25934` are reached on both RePlay3DO and 5DO (contradicts R19A's "0x25934/0x25948 never reached").
- The observed bad state is: module code at `0x33c60..0x33e24` replies to message `0x4b` with status `0xD13D1014` because `0x343a4` returns `0xD13D1014`.

FIRST EMULATOR-SIDE DIVERGING INPUT: **not isolated**. The next candidate boundary is the vtable target called by `0x343a4` (`LDR pc,[r2,#-0x2c]`, vtable object from `[0x35740]` at call time) and the kernel/service state it reads. This is upstream of the message reply, not a scheduler/0x22c90 defect.

No concrete emulator defect (`crates/<file>:<line>`) proven. No product fix applied.

## 5. Next discriminating experiment (no product changes)

1. RePlay3DO: break at `0x33c60` and trace-step through `0x343a4`/its vtable target to record the first negative return cause (which SWI/folio call returns `D13D1014` and why). Capture `--write-trace` for the vtable pointer at `0x35740` and the input structs used by `0x343a4`.
2. 5DO: obtain GPR-capable trace/breakpoint at `0x33c60` (or equivalent semantic point) for the same message-id/path; compare whether `0x343a4` returns success there. Without 5DO GPRs, this remains unobservable.
3. Compare port/message queue state and server-task readiness against 5DO RAM at the same semantic boundary (message reply decision), not by frame number.

## 6. Validation / constraints

- `cargo test -p replay3do-cli` (worktree): 0 tests, 0 failed.
- No product code changed. No BIOS/disc/real-name data copied into repo artifacts.
- Diagnostic runs only; no guest patching, no forced signal/return/descriptor, no timing hack.
