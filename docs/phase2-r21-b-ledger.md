# Phase 2 Round 21 — Lane B ledger (RePlay3DO vtable call tracing 0x33c60->0x343a4)

Model: `iceman-contributor-free` (worker B). Base: `2a61e36d8f2c10d8bfdaf07d036429849b223807`,
worktree `/tmp/r19s19/b21-boot`, branch `phase2/r21-b-boot`. No other worktree touched.

Scope: evidence prep only (no product fix). Goal: precise RePlay3DO-side input-state snapshot
for Opera comparison on the failing 0x33c60 -> 0x343a4 vtable dispatch path.

## Inputs and provenance

| Item | Identity |
|---|---|
| Pinned BIOS | `oss-3do-bios` (`22a16ce7...`), local path `/home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin` (not copied into repo) |
| Disc (local reproduction) | MEDIA-B-D1 (owner-managed local pairing; real name/path withheld from repo artifacts; discovered via local r26-run artifact metadata) |
| RePlay3DO | release `replay3do` built from this worktree (`cargo build -p replay3do-cli --release`) |
| Kernel/module RAM reference | `$HOME/r20-artifacts/ram-340.bin` (BE, 3 MiB), disassembled with `scripts/arm-disasm.py` |

R20A §1.3-2,4 and R19A §1 were read as context. No 5DO GPR-side capture was run in this round
(5DO comparison is pending supervisor direction).

## 1. Snapshot table (failing invocation)

All values are FACTS from RePlay3DO trace/dump on the pinned BIOS + MEDIA-B-D1 pairing.

| Field | Value | Evidence |
|---|---:|---|
| Call site | `0x33c60` (`BL 0x343a4`) in module code | disasm + breakpoint |
| Call-site frame / cpu_instr | frame 332 / 5,764,923 | `--break-pc 0x33c60` |
| Call-site registers | `r0=0x001f2548 r1=0x000364f0 r2=0x0 r3=0x0 r4=0x001f1d50 r5=0x0000004b r6=0x000364f0 r7=0x00034d74 r8=0x00034d74 r9=0x001f1d94 r10=0x000377f0 r11=0x00037f20 r12=0x0 sp=0x00037efc lr=0x00000000 cpsr=0x20000010 usr` | `--break-pc 0x33c60` dump |
| `r0` origin at call site | `[r9 + #0xc] = [0x001f1da0]` loaded by `0x33c5c LDR r0,[r9,#0xc]`; `r1` came from `r6` (`0x33c58 MOV r1,r6`) | disasm |
| 0x343a4 entry (same invocation) | frame 332 / 5,764,924, `lr=0x33c64`, `r0=0x001f2548`, `r1=0x000364f0`, `r9=0x001f1d94` | `--break-pc 0x343a4` |
| `[0x35740]` at 0x33c60 / 0x343a4 entry | `0x00000000` (uninitialized) | dump at break |
| Vtable ptr global | `0x00035740` (loaded by `0x343d8` literal at `0x34404`) | disasm |
| Vtable ptr writer | `pc=0x0003443c` (`STR r0,[r4,#0x4]!` in initializer `0x34408`) writes `0x001fbb90` (old `0x00000000`, width 4), frame 332 / instr 5,765,651 | `--write-trace 0x35740-0x35743` event |
| Vtable ptr init chain | `0x34424 BL 0x344c4` -> SWI `0x10004` (r0=0x104 r1=name "File" r2=1 r3=0) returns 3; `0x3442c SWI 0x10005` (r0=3 r1=0) returns 3; `0x34434 STR r0,[0x3573c]`; `0x34438 BL 0x34a4c` returns `0x001fbb90`; `0x3443c STR r0,[0x35740]` | events + disasm |
| `[0x35740]` after init (at 0x343d4) | `0x001fbb90` | `--break-pc 0x343d4` dump |
| 0x343d4 tail-call state | frame 332 / 5,765,658, `pc=0x343d4`, `r0=0x001f2548 r1=0x000364f0 r2=0x001fbb90 r3=0x3 r4=0x001f1d50 r5=0x4b r9=0x001f1d94 r10=0x377f0 r11=0x37f20 sp=0x37efc lr=0x33c64 cpsr=0x60000010 usr` | `--break-pc 0x343d4` |
| Tail-call target slot | `[r2 + (-0x2c)] = [0x001fbb90 - 0x2c] = [0x001fbb64]` | `0x343d4 LDR pc,[r2,#-0x2c]` |
| `vtable[-0x2c]` target | `0x0003fc38` (value at `0x1fbb64`) | memory dump at `0x1fbb40` |
| Target thunk | `0x3fc38: MOV r3,r1; MOV r2,#0; MVN r1,#0; B 0x3f758` (passes orig r0, r1=-1, r2=0, r3=orig r1) | disasm |
| Real target function | `0x3f758` (large stack frame, file/device IO path) | disasm |
| Failing nested SWI call | `SWI 0x10025` at `pc=0x3fa24`, frame 337 / instr 6,912,044, `r0=0x00030053 r1=0x00037e90 r2=0x0 r3=0xeb00074a r4=0x00040f00 r5=0x0 r6=0x00002c18 r7=0x00000800 r8=0x00001f00 r9=0x00036500 r10=0x000377f0 r11=0x00037ef8 sp=0x00037d40 lr=0x00000003 cpsr=0x20000010 usr` | `--break-pc 0x3fa24` + SWI event |
| Failing nested SWI return | `SWI 0x10025` returns `r0=0xD13D1014` at `pc=0x3fa28`, frame 929 / instr 130,268,175 | SWI return event |
| Failing branch/return path | `0x3fa24 SWI 0x10025` -> `0x3fa28 MOV r5,r0` (r5=D13D1014) -> `0x3fa44 TEQ r5,#0` / `0x3fa48 BNE 0x3fa88` -> `0x3fa88 TEQ r5,#0` / `0x3fa8c BNE 0x3fab4` -> cleanup `0x3facc BL 0x403e8` -> `0x3fadc LDR r0,[sp,#0x174]; 0x3fae0 SWI 0x10003` -> `0x3faec CMP r5,#0; 0x3faf0 BLT 0x3fbb0` -> ... -> `0x3fc10 LDR r0,[sp,#0x17c]; 0x3fc14 SWI 0x30001` -> `0x3fc20-0x3fc34` epilogue returns `r0=r5=D13D1014` to `0x33c64` | instruction trace |
| Caller-observed failure | `0x33c64 MOVS r5,r0` with `r0=D13D1014` (N set), `0x33c68 BMI 0x33df0` taken; later `0x33e24 SWI 0x10012` replies `r0=0x4b r1=D13D1014` | instruction trace |
| Earlier nested SWI 0x10025 (same IO req) | call `pc=0x3f878` frame 337 / instr 6,890,255 args `[0x30053,0x37e90,0,0]` -> return `pc=0x3f87c` frame 337 / instr 6,910,764 value `0x0` | SWI events |

## 2. Vtable object / [0x35740] evidence

### 2.1 [0x35740] writes (full observed range)

`--write-trace 0x35740-0x35743` (frame 0..929, stop at 0x25a38):

| Frame | CPU instr | PC | Addr | Value | Old | Width | Note |
|---:|---:|---:|---:|---:|---:|---:|---|
| 319 | 3,910,718 | `0x03004240` (svc) | `0x35740` | `0x00000000` | `0x00000000` | 1 | zero byte write (unrelated early init) |
| 327 | 4,850,111 | `0x00035ec8` (usr) | `0x35740` | `0x55555555` | `0x00000000` | 4 | pattern write (allocator/debug pattern; not final ptr) |
| 329 | 5,239,145 | `0x00035fd4` (usr) | `0x35740` | `0x00000000` | `0x55555555` | 4 | cleared |
| 332 | 5,765,651 | `0x0003443c` (usr) | `0x35740` | `0x001fbb90` | `0x00000000` | 4 | initializer stores vtable object ptr (failing invocation) |

The failing invocation's 0x343a4 entry saw `0x35740==0`; 0x343d8 called 0x34408, which
initialized and stored `0x001fbb90`.

### 2.2 Vtable object contents (live dump at frame 929, stop 0x25a38)

Dump `0x1fbb40..0x1fbbbf` (128 bytes):

```
001fbb40: 00 03 c8 a0 00 03 ad 10 00 03 8d 30 00 03 d1 c0
001fbb50: 00 03 c9 ac 00 03 c8 58 00 03 fc c0 00 03 fc a4
001fbb60: 00 03 fc 48 00 03 fc 38 00 03 f6 f0 00 03 f5 04
001fbb70: 00 03 f4 f0 00 03 f2 e8 00 03 fc 88 00 03 fc 94
001fbb80: 00 03 ec f4 00 03 f2 64 00 03 ed 70 00 03 ea ac
001fbb90: 00 02 68 18 00 02 6e 30 01 04 00 90 00 00 01 9c
001fbba0: 00 1f c7 b1 18 e1 00 10 00 00 00 03 00 00 00 38
001fbbb0: 00 00 00 00 00 00 00 01 00 0f 0e 03 00 03 8d 54
```

Key slots (object pointer = `0x1fbb90`):

| Slot | Address | Value | Note |
|---|---:|---:|---|
| `vtable[-0x30]` | `0x1fbb60` | `0x0003fc48` | used by `0x343a0` (`LDR pc,[r1,#-0x30]`) |
| `vtable[-0x2c]` | `0x1fbb64` | `0x0003fc38` | used by `0x343a4` (`LDR pc,[r2,#-0x2c]`) — failing path |
| `vtable[-0x28]` | `0x1fbb68` | `0x0003f6f0` | adjacent slot |
| object+0x00 | `0x1fbb90` | `0x00026818` | object header word |
| object+0x04 | `0x1fbb94` | `0x00026e30` | object header word |

### 2.3 Vtable object write trace (0x1fbb40-0x1fbbff)

`--write-trace 0x1fbb40-0x1fbbff` observed 164 writes total (0 dropped), all at frame 327/331/332:
- frame 327 `pc=0x18a80/0x18a84`: zero-fill (allocator clear)
- frame 331 `pc=0x14ad8/0x14adc`: zero-fill
- frame 331 `pc=0x14898/0x148a0/0x148b4/0x148e8`: vtable function-pointer install
  including `addr=0x1fbb64 val=0x0003fc38 pc=0x148b4` (the `-0x2c` target slot)
- frame 331 `pc=0x20634/.../0x201xx/0x141a4/0x141ac/0x38788/0x38790/0x1a0d0/0x1a0d8/0x1a914/0x1a940`: object header/body init
- frame 332 `pc=0x20c0c`: `addr=0x1fbbb4 val=0x00000001`

No writes to `0x1fbb40-0x1fbbff` after frame 332 were observed before the 0x25a38 stop (frame 929).
This means the vtable/object was constructed before the failing call and not mutated during the
failing 0x3f758 execution (FACT for this observed window).

## 3. 0x33c60 / 0x343a4 disassembly (pinned RAM image)

```
00033c58: e1a01006  MOV     r1, r6
00033c5c: e599000c  LDR     r0, [r9, #0xc]
00033c60: eb0001cf  BL      0x343a4
00033c64: e1b05000  MOVS    r5, r0
00033c68: 4a000060  BMI     0x33df0

000343a4: e1a0c00d  MOV     r12, sp
000343a8: e92dd830  STMDB   sp!, {r4-r5, r11-r12, lr, pc}
000343ac: e24cb004  SUB     r11, r12, #0x4
000343b0: e15d000a  CMP     sp, r10
000343b4: bbffcf63  BLLT    0x28148           ; stack check
000343b8: e1a05000  MOV     r5, r0             ; save arg0
000343bc: e1a04001  MOV     r4, r1             ; save arg1
000343c0: eb000004  BL      0x343d8           ; resolve vtable object ptr
000343c4: e1a02000  MOV     r2, r0             ; r2 = object ptr
000343c8: e1a01004  MOV     r1, r4             ; restore arg1
000343cc: e1a00005  MOV     r0, r5             ; restore arg0
000343d0: e91b6830  LDMDB   r11, {r4-r5, r11, sp, lr}
000343d4: e512f02c  LDR     pc, [r2, #-0x2c]   ; tail-call vtable[-0x2c]

000343d8: e1a0c00d  MOV     r12, sp
000343dc: e92dd810  STMDB   sp!, {r4, r11-r12, lr, pc}
000343e0: e24cb004  SUB     r11, r12, #0x4
000343e4: e15d000a  CMP     sp, r10
000343e8: bbffcf56  BLLT    0x28148
000343ec: e59f4010  LDR     r4, [pc, #0x10]    ; r4 = &0x35740
000343f0: e5940000  LDR     r0, [r4]            ; r0 = [0x35740]
000343f4: e3300000  TEQ     r0, #0
000343f8: 0b000002  BLEQ    0x34408           ; lazy init if NULL
000343fc: e5940000  LDR     r0, [r4]
00034400: e91ba810  LDMDB   r11, {r4, r11, sp, pc}
00034404: 00035740  ; literal (&global vtable ptr)
```

## 4. Failing target path (why D13D1014)

### 4.1 Target

- `0x343a4` tail-calls `[0x1fbb90 - 0x2c] = [0x1fbb64] = 0x0003fc38`.
- `0x3fc38` thunks to `0x3f758` with `(r0=arg0=0x1f2548, r1=0xFFFFFFFF, r2=0, r3=arg1=0x364f0)`.
- `0x3f758` is a large function (stack frame `0x1d8+`, SWIs `0x30000`, `0x10025`, `0x10003`, `0x30001`).

### 4.2 Nested SWI calls (observed)

| SWI | PC | Frame / instr | Args (r0-r3) | Return PC | Frame / instr | Return r0 |
|---|---:|---:|---|---:|---:|---:|
| `0x10025` | `0x3f878` | 337 / 6,890,255 | `0x00030053, 0x00037e90, 0x00000000, 0x00000000` | `0x3f87c` | 337 / 6,910,764 | `0x00000000` |
| `0x10025` | `0x3fa24` | 337 / 6,912,044 | `0x00030053, 0x00037e90, 0x00000000, 0xeb00074a` | `0x3fa28` | 929 / 130,268,175 | `0xD13D1014` |

The failing call is the second `0x10025` (same handle `0x30053`, same IO req pointer `0x37e90`).
It blocks from frame 337 until frame 929 and returns `D13D1014`.

### 4.3 Failing-branch / return path (instruction trace, pre-exec registers)

At SWI return (frame 929):

```
0x3fa28: MOV r5, r0        ; r0=D13D1014 -> r5=D13D1014
0x3fa2c: LDR r0, [sp,#0x15c]
...
0x3fa38: LDR r0, [sp,#0x140]
0x3fa3c: TEQ r0, #0
0x3fa40: BEQ 0x3fa88       ; (not taken in this trace slice)
0x3fa44: TEQ r5, #0        ; compares saved SWI result
0x3fa48: BNE 0x3fa88       ; TAKEN because r5=D13D1014 (non-zero)
0x3fa88: TEQ r5, #0
0x3fa8c: BNE 0x3fab4       ; TAKEN (error path)
0x3fab4..0x3facc: cleanup/log path, BL 0x403e8
0x3fadc: LDR r0,[sp,#0x174]
0x3fae0: SWI 0x10003        ; close/cleanup handle
0x3faec: CMP r5,#0
0x3faf0: BLT 0x3fbb0       ; TAKEN (negative error)
...
0x3fc10: LDR r0,[sp,#0x17c]
0x3fc14: SWI 0x30001        ; cleanup/yield SWI observed before epilogue
0x3fc20: LDR r0,[r11,#-0x28]
0x3fc24: TEQ r0,#0
0x3fc28: LDRNE r0,[r11,#-0x28]
0x3fc2c: STRNE r4,[r0]
0x3fc30: MOV r0,r5          ; return r5 (D13D1014)
0x3fc34: LDMDB r11,{r4-r9,r11,sp,pc} -> returns to 0x33c64
```

Caller path after return:

```
0x33c64: MOVS r5,r0         ; r0=D13D1014, N=1
0x33c68: BMI 0x33df0        ; TAKEN
...
0x33e24: SWI 0x10012        ; ReplyMsg/CompleteMsg with r0=msg 0x4b, r1=D13D1014
```

Conclusion (FACT): the D13D1014 seen by 0x33c60 is the direct return value of SWI `0x10025` at
`0x3fa24` inside `0x3f758` (vtable target `-0x2c`), propagated via `r5` to the caller and then
replied as message status. It is not loaded as a `D13D1014` literal inside `0x3f758`.

## 5. Relevant structs / memory snapshots

### 5.1 IO request at `0x37e90` (SWI 0x10025 arg1, frame 337 at 0x3fa24)

```
00037e90: 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01
00037ea0: 00 00 00 00 00 00 00 00 00 04 17 00 00 00 18 00
00037eb0: 00 1f 1b 80 00 03 00 53 00 1f 1c b0 00 04 00 51
00037ec0: 00 00 00 00 00 1f 25 48 ff ff ff ff 00 00 00 00
00037ed0: 00 03 64 f0 00 1f 1d 50 00 00 00 4b 00 03 64 f0
00037ee0: 00 03 4d 74 00 03 4d 74 00 1f 1d 94 00 03 7f 20
00037ef0: 00 03 7e fc 00 03 3c 64 00 03 f7 64 00 00 00 1b
00037f00: 00 00 00 4b 00 20 00 00 00 03 4d 74 00 03 4e 6c
00037f10: 00 02 6e 30 00 03 7f 38 00 03 7f 24 00 03 41 9c
00037f20: 00 03 3c 24 00 00 02 00 00 00 00 49 00 03 7f 5c
00037f30: 00 03 7f 3c 00 02 8c 7c 00 03 41 30 00 00 00 0b
00037f40: 00 03 4e 6c 00 03 4e 84 00 02 6e 30 00 02 80 10
00037f50: 00 03 7f 78 00 03 7f 60 00 02 8e 54 00 02 8b c4
00037f60: 00 02 b9 8c 00 00 00 02 00 01 73 c0 00 02 80 00
00037f70: 00 03 7f 7c 00 02 81 28 00 02 8d d8 00 00 00 00
00037f80: 00 00 00 00 00 00 00 00 01 02 00 80 00 00 00 20
```

Notable fields (FACT by value match): `+0x24=0x001f1b80` (item whose status becomes D13D1014
during SWI handling), `+0x28=0x00030053` (handle, matches r0), `+0x34=0x001f2548` (arg0 name
buffer), `+0x40=0x000364f0` (arg1), `+0x44=0x001f1d50`, `+0x48=0x4b`.

### 5.2 Item at `0x1f1b80` (frame 337, at SWI 0x10025 call)

```
001f1b80: 00 00 00 00 00 1f 13 ac 01 0e 00 b0 00 00 00 8c
001f1b90: 00 00 00 00 00 00 00 00 00 03 00 53 00 00 00 1a
001f1ba0: 00 00 00 00 00 1f 1d 08 00 1f 1d 04 00 1f 1c b0
001f1bb0: 00 00 00 00 01 02 00 00 00 00 00 00 00 00 00 00
001f1bc0: 00 00 00 00 00 00 00 00 00 00 00 00 00 03 65 00
001f1bd0: 00 00 08 00 00 00 08 00 00 00 00 01 00 00 00 00
001f1be0: 00 00 00 00 00 00 00 00 00 00 00 1a 00 00 00 00
001f1bf0: 00 00 00 00 00 00 00 01 00 00 00 01 00 00 00 01
```

At SWI call time `+0x5c` (`0x1f1bdc`) is `0x00000001`. During SWI 0x10025 handling (kernel side),
`0x32384` stores `D13D1014` into `[item+0x5c]` (R19A mechanism; observed by return/load path:
`0x1ba98 LDR r0,[r4,#0x5c]!` loaded `D13D1014` from `0x1f1bdc` before returning to 0x3fa28).

### 5.3 Arg0 name buffer at `0x1f2548` (frame 337)

```
001f2548: 24 66 6f 6c 69 6f 73 2f 4f 70 65 72 61 6d 61 74  "$folios/Operamat"
001f2558: 68 2e 70 72 69 76 66 6f 6c 69 6f 00 00 1f 26 04  "h.privfolio..."
...
```

Contains `"$folios/Operamath.privfolio"` (NUL-terminated). This matches the OpenFolio/privserver
name context from R20A.

### 5.4 Arg1 at `0x364f0` (frame 337)

```
000364f0: 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00
00036500: eb 00 07 4a eb 00 09 6b e1 a0 00 00 eb 00 00 3b
00036510: ef 00 00 11 00 00 13 90 00 00 12 28 00 00 00 00
00036520: 00 00 06 60 00 00 00 00 00 00 00 00 40 00 00 00
```

Arg1 points at module data/code area (`0x36500` is executable ARM code).

## 6. What Opera must provide to compare (same semantic point)

To decide whether RePlay3DO diverges before or inside this vtable/SWI path, Opera/5DO should
provide for the same pinned BIOS + MEDIA-B-D1 pairing (same semantic invocation, not frame-matched):

1. **Call-site state at `0x33c60` (first failing-or-corresponding invocation)**: r0-r15, CPSR, mode.
   Key expected compare: `r0` (arg0 ptr), `r1` (arg1 ptr), `r9` context, `lr`.
2. **0x343a4/0x343d4 dispatch state**: `[0x35740]` value at entry; after init value; resolved
   target at `[[0x35740]-0x2c]`; r0-r3 at `0x343d4`.
3. **Vtable object snapshot** around `obj = [0x35740]` (at least `obj-0x50 .. obj+0x40`) and
   writer PC/value history for `0x35740` and `obj-0x2c`.
4. **SWI 0x10025 calls inside 0x3f758**: for each call at `0x3f878` and `0x3fa24` capture
   r0-r3, IO req struct at r1 (`0x100` bytes), and return r0 + return PC/frame-equivalent.
5. **IO request struct at r1 of failing 0x10025** (our `0x37e90` snapshot above): compare all
   pointers/IDs, especially `+0x24` item pointer, `+0x28` handle, `+0x34` name ptr, `+0x40` arg1.
6. **Item status at IO-req `+0x24` (`0x1f1b80` in ours)** before SWI, and whether kernel stores
   `D13D1014` to `item+0x5c` during SWI handling (R19A 0x32384 path) or returns success.
7. **Return-path decision**: whether 0x3fa28 receives `D13D1014` or `0`; if `D13D1014`, the
   kernel-side reason/code path (same 0x32384 invalid-item-type check or different).

Minimum discriminator: if Opera's SWI 0x10025 at the equivalent 0x3fa24 call returns `0`, the
divergence is inside SWI 0x10025 kernel handling / item state, not in 0x343a4 dispatch. If Opera
returns `D13D1014` too but later recovers, divergence is downstream.

## 7. Exact commands (anonymized disc)

Build (worktree):

```sh
cargo build -p replay3do-cli --release
```

Run 1 — failing return context + 0x35740 write trace + vtable dump:

```sh
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x25a38 \
  --instructions /tmp/r21b-run1.inst.txt --instruction-limit 500000 --instruction-byte-limit 268435456 \
  --events /tmp/r21b-run1.events.jsonl --event-limit 200000 \
  --filter breakpoint,swi_call,swi_return,exception,exception_return,mode_change,fiq,timer,memory_write \
  --write-trace 0x35740-0x35743 \
  --dump-addr 0x35740 --dump-len 64 \
  --json
```

Run 2 — vtable object dump at failure stop:

```sh
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x25a38 \
  --dump-addr 0x1fbb40 --dump-len 128 \
  --json
```

Run 3 — 0x33c60 call-site state + 0x35740 pre-init:

```sh
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x33c60 \
  --dump-addr 0x35740 --dump-len 16 \
  --events /tmp/r21b-run3.events.jsonl --event-limit 200000 \
  --filter breakpoint,swi_call,swi_return,exception,exception_return,mode_change,fiq,timer,memory_write \
  --write-trace 0x35740-0x35743 \
  --json
```

Run 4 — 0x343d4 tail-call state (resolved vtable ptr / target args):

```sh
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x343d4 \
  --dump-addr 0x35740 --dump-len 16 \
  --json
```

Run 5 — vtable-object write trace:

```sh
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x25a38 \
  --events /tmp/r21b-vtable-writes.jsonl --event-limit 200000 \
  --filter breakpoint,swi_call,swi_return,exception,exception_return,mode_change,fiq,timer,memory_write \
  --write-trace 0x1fbb40-0x1fbbff \
  --json
```

Run 6 — failing SWI 0x10025 call-site state + IO req dump:

```sh
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x3fa24 \
  --dump-addr 0x37e90 --dump-len 256 \
  --instructions /tmp/r21b-run-fa24.inst.txt --instruction-limit 20000 --instruction-byte-limit 268435456 \
  --json
```

Run 7/8 — arg/item dumps at failing SWI call:

```sh
# dump 0x1f1b80 (item referenced by IO req +0x24)
./target/release/replay3do trace ... --break-pc 0x3fa24 --dump-addr 0x1f1b80 --dump-len 128 --json
# dump 0x1f2548 (arg0 name buffer)
./target/release/replay3do trace ... --break-pc 0x3fa24 --dump-addr 0x1f2548 --dump-len 128 --json
# dump 0x364f0 (arg1)
./target/release/replay3do trace ... --break-pc 0x3fa24 --dump-addr 0x364f0 --dump-len 64 --json
```

## 8. Limitations / residual risks

- No 5DO/Opera-side GPR/memory capture for this same invocation in this round; comparison is
  blocked on supervisor-provided Opera evidence (see §6).
- This round does not prove the emulator-side root cause of SWI 0x10025 returning `D13D1014`.
  It localizes the RePlay3DO-side propagation path only.
- The 0x3f758 full control/data flow was not exhaustively traced (function is large and the
  500k-instruction tail did not include its entry). The evidence is sufficient for the
  failing-return path and nested SWI return values, but not for every internal branch.
- No product code changed. No BIOS/disc image or real disc name/path copied into repo artifacts.
- Existing `cargo test -p replay3do-cli` was not re-run in this round (no code change; build only).

## 9. R21-B redeploy: kernel-internal trace during blocked SWI 0x10025 (frame 337 -> 929)

Scope: evidence only (no product fix). Same pinned BIOS + MEDIA-B-D1 (anonymized). Existing trace features only.
Runs stopped at `0x25a38` (frame 929), which covers the full 0x3fa24-call -> 0x3fa28-error-return window.

### 9.1 (a) Writer PC of item+0x5c = D13D1014 + call chain

`--write-trace 0x1f1bdc-0x1f1bdf` (item `0x1f1b80+0x5c`, frames 0..929):

| Frame | Instr | PC | Addr | Value | Old | Width | Note |
|---:|---:|---:|---:|---:|---:|---:|---|
| 327 | 4,791,102 | `0x18a80` | `0x1f1bdc` | `0x0` | `0x0` | 4 | allocator clear |
| 336 | 6,604,958 | `0x14ad8` | `0x1f1bdc` | `0x0` | `0x0` | 4 | zero |
| 336 | 6,686,633 | `0x2a72c` | `0x1f1bdc` | `0x64` | (byte) | 1 | byte write |
| 337 | 6,752,902 | `0x1a27c` | `0x1f1bdc` | `0x0001002a` | `0x6475636b` | 4 | init/status |
| 337 | 6,771,967 | `0x14adc` | `0x1f1bdc` | `0x0` | `0x0001002a` | 4 | clear |
| 337 | 6,772,800 | `0x1bb08` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,793,518 | `0x39e44` | `0x1f1bdc` | `0x0` | `0x0` | 4 | status copy path (0 value) |
| 337 | 6,839,917 | `0x1bb08` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,853,569 | `0x14adc` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,854,410 | `0x1bb08` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,873,333 | `0x39e44` | `0x1f1bdc` | `0x0` | `0x0` | 4 | status copy path (0 value) |
| 337 | 6,876,973 | `0x1bb08` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,889,081 | `0x14adc` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,890,463 | `0x1bb08` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 337 | 6,909,483 | `0x39e44` | `0x1f1bdc` | `0x0` | `0x0` | 4 | status copy path (0 value) |
| 337 | 6,912,252 | `0x1bb08` | `0x1f1bdc` | `0x0` | `0x0` | 4 | clear |
| 929 | 130,266,894 | `0x39e44` | `0x1f1bdc` | `0xD13D1014` | `0x0` | 4 | **failing status propagation** |

Direct writer (frame 929): `pc=0x39e44` (`STR r0,[r6,#0x5c]`, `r0=D13D1014`, `r6=0x001f1b80`, `lr=0x39e0c`).
Call-chain context (instruction trace, pre-exec): `0x14178..0x14198` returned to `0x39e0c`;
`0x39e0c LDR r0,[r4,#0x5c]!` loaded `D13D1014` from `[0x1f2a00+0x5c]=0x1f2a5c` (`r4` became `0x1f2a5c`);
`0x39e10..0x39e2c` checked low bits and branched to `0x39e44`, which stored `D13D1014` to `[0x1f1b80+0x5c]`.

Origin of the `D13D1014` value (same frame-929 SWI 0x10025 kernel handling window):
`0x32440 STR r2,[r1,#0x5c]!` (`r0=0x001fd5f0 item, r1=0x001f2a00, r2=D13D1014, lr=0x32828`) stored
`D13D1014` to `0x1f2a5c`. Call chain: `0x32818..0x32824 BLNE 0x32384` -> `0x32384` checked item
`0x001fd5f0` type byte (`[r0,#0x10e] == 0` => `r3=0xffffffff`), took out-of-range default
(`0x32398 B 0x32440`) and stored `D13D1014` (R19A mechanism). This status was then propagated to
`0x1f1b80+0x5c` by `0x39e44`, and SWI 0x10025 returned `D13D1014` to `0x3fa28`.

### 9.2 (b) item+0x10e history

`--write-trace 0x1f1c8e-0x1f1c8e` (item `0x1f1b80+0x10e`):

| Frame | Instr | PC | Addr | Value | Old | Width |
|---:|---:|---:|---:|---:|---:|---:|
| 336 | 6,686,633 | `0x2a72c` | `0x1f1c8e` | `0x63` | (byte, prior unset) | 1 |

No other writes observed (0..929). The item `0x1f1b80` type byte was set to `0x63` (non-zero) at frame 336.

Important distinction (FACT): the D13D1014 decision was made on a *different* item, `0x001fd5f0`
(checked at `0x32384`, type byte `[0x001fd5f0+0x10e] == 0` as shown by `r3=0xffffffff` before
`0x32394/0x32398`), not on `0x1f1b80`.

### 9.3 (c) Deferred-cleanup list contents (anchor 0x1fbc24 / sentinel 0x1fbc3c)

List walk convention (from `0x3d4a0..0x3d52c` disasm): head pointer at `base+0xa8 = 0x1fbc38`,
sentinel at `base+0xac = 0x1fbc3c`; node next `[r9+0x00]`, item ptr `[r9+0x44]`, flags `[r9+0x48]`;
dispatch uses item `[r8+0x78]` / `[r8+0x7c]`.

**Frame 332 (at `0x211a8`)** dump `0x1fbc20..0x1fbc7f`:

```
001fbc20: 00 1f bc 18 00 00 00 00 00 00 00 00 01 02 00 80
001fbc30: 00 00 00 20 00 03 87 ec 00 1f bc 3c 00 00 00 00
001fbc40: 00 1f bc 38 00 00 00 00 00 00 00 00 01 02 00 80
001fbc50: 00 00 00 20 00 03 87 f8 00 1f 36 00 00 00 00 00
001fbc60: 00 1f 36 00 00 00 00 00 00 00 00 00 01 02 00 80
001fbc70: 00 00 00 20 00 03 88 00 00 1f bc 7c 00 00 00 00
```

`[0x1fbc38] = 0x001fbc3c` (sentinel), `[0x1fbc40] = 0x001fbc38` => **empty list**.

**Frame 929 (at `0x25a38`)** dump `0x1fbc20..0x1fbc7f`:

```
001fbc20: 00 1f bc 18 00 00 00 00 00 00 00 00 01 02 00 80
001fbc30: 00 00 00 20 00 03 87 ec 00 1f 14 40 00 00 00 00
001fbc40: 00 1f 14 40 00 00 00 00 00 00 00 00 01 02 00 80
001fbc50: 00 00 00 20 00 03 87 f8 00 1f 18 a0 00 00 00 00
001fbc60: 00 1f 36 00 00 00 00 00 00 00 00 00 01 02 00 80
001fbc70: 00 00 00 20 00 03 88 00 00 1f bc 7c 00 00 00 00
```

`[0x1fbc38] = 0x001f1440` => first node `0x1f1440`.

Node `0x1f1440` dump (frame 929):

```
001f1440: 00 1f bc 3c 00 1f bc 38 03 01 00 90 00 00 00 a4
001f1450: 00 1f 14 64 00 00 00 00 00 00 00 4c 00 00 00 3d
001f1460: 00 00 00 00 63 64 2d 72 6f 6d 00 00 00 00 00 00
001f1470: 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00
001f1480: 00 00 00 00 00 1f 12 e0 00 00 00 42 00 00 08 00
001f1490: 00 04 e2 00 25 84 f8 55 00 00 00 00 00 00 00 01
```

- `next = [0x1f1440] = 0x001fbc3c` (sentinel) — single node.
- `prev = [0x1f1444] = 0x001fbc38`
- `item = [0x1f1484] = 0x001f12e0`
- `flags = [0x1f1488] = 0x00000042`
- name = `"cd-rom"`

Item `0x1f12e0` dispatch fields (frame 929):

```
001f12e0: 00 1f 11 20 00 1f c5 a0 01 0f 01 10 00 00 01 54
...
001f1350: 01 00 00 00 00 03 92 98 00 03 93 a8 00 03 9b e8
001f1360: 00 03 9d 08 00 03 9d cc 00 00 00 00 00 00 00 00
```

- `[item+0x78] = [0x1f1358] = 0x000393a8` (cd-rom dispatch)
- `[item+0x7c] = [0x1f135c] = 0x00039be8`

**Task node (dispatch `0x3db3c`) absence:** confirmed. Only node present is cd-rom (`0x393a8`).
No `0x3db3c` dispatch observed in list. This matches R16 (R16 also notes `0x3db3c` appears only as
static literal at `0x3a7a4`).

### 9.4 (d) Who executes 0x33c60 (task context evidence)

`0x33c60` is executed synchronously by the loader task (usr mode), not by a server task after context switch.

Evidence (FACT):
- `0x33c60` call site: frame 332, `usr`, `cpsr=0x20000010`, `r0=0x1f2548 r1=0x364f0 r9=0x1f1d94 r10=0x377f0 r11=0x37f20 sp=0x37efc lr=0`.
- `0x343a4` entry / `0x343d4` tail-call: same task frame (`r10=0x377f0 r11=0x37f20 sp=0x37efc lr=0x33c64`, usr).
- Failing SWI `0x10025` at `0x3fa24` (inside target `0x3f758`): frame 337, `usr`, `r10=0x377f0 r11=0x37ef8 sp=0x37d40 lr=0x3` (same stack family).
- SWI `0x10025` return at `0x3fa28`: frame 929, same usr stack family (`r10=0x377f0 r11=0x37ef8 sp=0x37d40`), `r0=D13D1014`.
- `0x3f758` epilogue returns to `0x33c64` (frame 929, `r10=0x377f0 r11=0x37f20 sp=0x37efc`), then `0x33e24 SWI 0x10012` from same task.

Mode/SWI activity during block window 337..929 (from event trace, 88 SWI calls/returns, 21 mode_change events):
- mode_change events are only `fiq -> svc` (21). No usr<->svc mode_change events recorded.
- SWI 0x10025 calls in window: `pc=0x3f878` frame 337 -> ret `0x3f87c` value `0x0`; `pc=0x3fa24` frame 337 -> ret `0x3fa28` frame 929 value `0xD13D1014`.
- Last SWI in window is `0x10012` at `pc=0x33e24` frame 929 (the loader task's ReplyMsg after 0x3fa24 returns), confirming same task resumes and replies.
- Other SWIs in window are kernel/module service calls observed in SVC/kernel handling (e.g. `0x1000e`, `0x30004`, `0x10007/0x10006` from PCs such as `0x3d810/0x1d11c`); they do not show a server-task execution of 0x33c60.

Conclusion (FACT): the 0x33c60/0x3f758 path is the loader task's synchronous execution; it blocks in kernel on SWI 0x10025 and resumes in the same context at frame 929.

### 9.5 (e) Signal 0x100 delivery attempts to TCB 0x1ff840 during block

`--write-trace 0x1ff870-0x1ff873` (TCB `0x1ff840 + 0x30` pending, frames 0..929):

| Frame | Instr | PC | Addr | Value | Old | Width |
|---:|---:|---:|---:|---:|---:|---:|
| 327 | 4,794,631 | `0x18a84` | `0x1ff870` | `0x0` | `0x0` | 4 |
| 327 | 4,811,617 | `0x14adc` | `0x1ff870` | `0x0` | `0x0` | 4 |
| 336 | 6,722,742 | `0x22b0c` | `0x1ff870` | `0x24` | `0x0` | 4 |
| 337 | 6,773,186 | `0x22b0c` | `0x1ff870` | `0xc` | `0x24` | 4 |
| 337 | 6,854,841 | `0x22b0c` | `0x1ff870` | `0xc` | `0xc` | 4 |
| 337 | 6,890,956 | `0x22b0c` | `0x1ff870` | `0xc` | `0xc` | 4 |
| 337 | 6,912,706 | `0x22b0c` | `0x1ff870` | `0xc` | `0xc` | 4 |

No writes after frame 337 instr 6,912,706 (the last is just after the 0x3fa24 SWI call at instr 6,912,044).
No `0x100` bit is ever set in pending `0x1ff870` during 0..929. No 0x100 delivery attempt observed.

### 9.6 Link to R16 Task-node absence (evidence-limited)

**Connects (FACT):**
- R16's structural precondition remains present: deferred-cleanup list lacks Task node (`0x3db3c`) and contains only cd-rom (`0x393a8`) at frame 929 (and is empty at frame 332). No `0x100` pending bit is delivered to TCB `0x1ff840` during the 337-929 block.

**Does not connect as the direct cause of this specific return (FACT):**
- The blocked SWI `0x10025` at `0x3fa24` **returns** at frame 929 with `D13D1014` (it does not hang forever in this window). The `D13D1014` is produced by kernel item-type validation: item `0x001fd5f0` has type byte 0 at check time (`0x32384` default path) => `0x32440` stores `D13D1014` to `0x1f2a5c` => `0x39e44` propagates to `0x1f1bdc` => SWI returns `D13D1014`.
- This is a different failure mode than R16's "SWI 0x10025 never returns because 0x100 never arrives". The missing Task node / missing 0x100 signal may still be necessary upstream context, but this trace shows the immediate failing decision is the 0x32384 invalid-item-type path on `0x001fd5f0`, not a timeoutless non-return.

**Unresolved:** why `0x001fd5f0` type byte is 0 at this check (upstream). No emulator-side cause proven.

### 9.7 Commands (anonymized disc)

```sh
# write-trace item+0x5c, item+0x10e, TCB pending during block
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 1000 --no-audio --break-pc 0x25a38 \
  --events /tmp/r21b-block-writes.jsonl --event-limit 200000 \
  --filter breakpoint,swi_call,swi_return,exception,exception_return,mode_change,fiq,timer,memory_write \
  --write-trace 0x1f1bdc-0x1f1bdf --write-trace 0x1f1c8e-0x1f1c8e --write-trace 0x1ff870-0x1ff873 \
  --json

# deferred-cleanup list snapshots
./target/release/replay3do trace ... --break-pc 0x211a8 --dump-addr 0x1fbc20 --dump-len 96 --json
./target/release/replay3do trace ... --break-pc 0x25a38 --dump-addr 0x1fbc20 --dump-len 96 --json
./target/release/replay3do trace ... --break-pc 0x25a38 --dump-addr 0x1f1440 --dump-len 96 --json
./target/release/replay3do trace ... --break-pc 0x25a38 --dump-addr 0x1f12e0 --dump-len 160 --json
```

## 10. R21-B redeploy2: enumeration identify trace (device-type / Task-descriptor absence)

Scope: evidence only (no product fix). Same pinned BIOS + MEDIA-B-D1 (anonymized). Existing trace features + one /tmp diagnostic harness (core API; no product code change).

Goal: trace identify results per walker/gate invocation (R17 groups) and determine why no type-2 Task descriptor is produced.

### 10.1 Gate calls (0x3ad10) — 29 calls, matching R17 groups

Harness breakpoints: `0x3ad10` (gate), `0x3a34c` (after `BL 0x404a8` identify return in walker), `0x3a38c` (magic/type check), `0x3a474` (descriptor dispatch), `0x1bafc` (identify-chain entry). Frames 0..400.

| Gate# | dev (r0) | idx (r1) | frame | walker identify reached? (0x3a34c/0x3a38c hit) | dispatch 0x3a474 |
|---:|---:|---:|---:|---|---|
| 1 | 0x20 | 0 | 331 | no | no |
| 2 | 0x20 | 1 | 331 | yes (9 identify iterations) | no |
| 3 | 0x20 | 2 | 331 | no | no |
| 4 | 0x20 | 3 | 331 | yes (9 identify iterations) | no |
| 5 | 0x20 | 4 | 331 | no | no |
| 6 | 0x20 | 5 | 331 | yes (9 identify iterations) | no |
| 7 | 0x20 | 6 | 332 | no | no |
| 8 | 0x20 | 7 | 332 | no | no |
| 9 | 0x2c | 0 | 332 | yes (1 identify iteration) | **yes** |
| 10 | 0x25 | 0 | 337 | no | no |
| 11 | 0x25 | 1 | 337 | no | no |
| 12 | 0x27 | 0 | 337 | no | no |
| 13 | 0x27 | 1 | 337 | no | no |
| 14 | 0x27 | 2 | 337 | no | no |
| 15 | 0x27 | 3 | 337 | no | no |
| 16 | 0x27 | 4 | 337 | no | no |
| 17 | 0x27 | 5 | 337 | no | no |
| 18 | 0x27 | 6 | 337 | no | no |
| 19 | 0x27 | 7 | 337 | no | no |
| 20 | 0x27 | 8 | 337 | no | no |
| 21 | 0x27 | 9 | 337 | no | no |
| 22 | 0x27 | 10 | 337 | no | no |
| 23 | 0x27 | 11 | 337 | no | no |
| 24 | 0x27 | 12 | 337 | no | no |
| 25 | 0x27 | 13 | 337 | no | no |
| 26 | 0x27 | 14 | 337 | no | no |
| 27 | 0x37 | 0 | 337 | no | no |
| 28 | 0x34 | 0 | 337 | no | no |
| 29 | 0x34 | 1 | 337 | no | no |

Notes (FACT): "walker identify reached" means 0x3a34c/0x3a38c breakpoints hit for that gate window. 0x3ad10 tail-calls 0x3a194 only when gate conditions pass (`0x3ad10..0x3ad70` checks + `0x403c0` result); gates with no 0x3a34c/0x3a38c evidence were rejected before the identify loop or did not reach 0x3a34c.

### 10.2 Identify results for walker-reached gates

All walker-reached gates used ctx `r5=0x1f2a00`.

| Gate# | dev/idx | desc (r7) | ident iters | ret (r0 after 0x404a8) | ctx+0x5c | desc word0 | desc bytes1-5 | desc byte6 (type) | desc+0x60 | magic check result | dispatch |
|---:|---|---:|---:|---|---|---:|---:|---:|---:|---|---|
| 2 | 0x20/1 | 0x1f2970 | 9 | 0x0 (all) | 0x00000000 (all) | 00 00 00 00 | 00 00 00 00 00 | 00 | 00000000 | fail (BNE at 0x3a38c) all 9 | no |
| 4 | 0x20/3 | 0x1f2970 | 9 | 0x0,0x0, then 0xD57B900D x7 | 0 then D57B900D | 00 00 00 00 | 00 00 00 00 00 | 00 | 00000000 | fail for first 2; later iterations skipped magic (BLT at 0x3a358 due to negative ret) | no |
| 6 | 0x20/5 | 0x1f2970 | 9 | 0x0 (all) | 0x00000000 (all) | 00 00 00 00 | 00 00 00 00 00 | 00 | 00000000 | fail (BNE at 0x3a38c) all 9 | no |
| 9 | 0x2c/0 | 0x1f14f0 | 1 | 0x0 | 0x00000000 | 01 5a 5a 5a | 5a 5a 5a 5a 5a | 01 | 00000001 | pass | **yes** (0x3a474 reached) |

Dispatch (gate 9): `0x3a474` hit with `r7_desc=0x1f14f0`, descriptor bytes0..6 = `01 5a 5a 5a 5a 5a 5a 01` (type=1), `desc+0x60=0x00000001`. This is the only dispatch. Consistent with R17 "only inv8 dev 0x2c passes" (same dev/idx; numbering differs by counting convention).

### 10.3 Descriptor write trace (0x1f2970 / 0x1f14f0, frames 0..400)

`--write-trace 0x1f2970-0x1f29df --write-trace 0x1f14f0-0x1f155f --break-pc 0x25a38` (no 25a38 hit by frame 400).

- `0x1f2970` (0x20 group descriptor): 2454 writes total. No write sets magic bytes 1-5 to `0x5a` and no write sets byte 6 to `0x02`. Byte 1-6 last observed writes were `0x00` (`pc=0x2937c`, frame 332). Buffer is later used for unrelated data (ASCII path bytes written by `0x3ffa4`/`0x3ff90`, e.g. "boot/System/Audio..." around off 0x08+), so absence of magic is not due to lack of writes to the buffer — it was never filled with a valid device-descriptor magic.
- `0x1f14f0` (0x2c group descriptor): 124 writes total in 0..400 window; buffer is reused/overwritten after dispatch (e.g. off 0x0 written by `0x1cd48` frame 337). Breakpoint evidence at 0x3a34c/0x3a38c/0x3a474 (frame 332) proves it held valid magic/type=1 at dispatch time.

### 10.4 0x1bafc observations (noisy attribution)

`0x1bafc` was hit in every gate window (1-117 entries depending on gate), but `0x1bafc` is a general function (many lr values/contexts). This harness did not filter to the `0x404a8->0x381a4->0x1bce8->0x1bafc` chain per iteration, so per-gate 1bafc counts are not a clean identify-chain metric. The identify return value is instead captured directly at `0x3a34c` (post-`BL 0x404a8`) which answers the requested identify-result question.

### 10.5 Task-candidate identification (FACT-limited)

- **No observed group produced a type-2 descriptor.** The only successful descriptor was gate 9 (`0x2c`, idx 0) with type=1 (cd-rom). All other walker-reached groups (0x20/idx1,3,5) produced no magic and type byte remained 0; gate 4 also returned `D57B900D` on 7/9 iterations.
- **No observed group wrote type=2 at `[r7+6]` or magic `0x5a` for non-0x2c groups** in the traced descriptor buffers.
- Gates not reaching the walker (including 0x20/idx0,2,4,6,7, 0x25/*, 0x27/*, 0x37/*, 0x34/*) were rejected before 0x3a34c; this trace does not show their identify result because identify was not executed.
- Therefore a specific "Task candidate group X is type-2 but fails at PC..." cannot be identified from this run: type-2 is absent entirely (not present-but-failing). This is consistent with R16 ("device enumeration at frame 219 lacks the Task descriptor; type-2 Task path never invoked").

### 10.6 Commands (anonymized disc)

/tmp diagnostic harness (outside worktree): Rust harness using `replay3do-core` API with breakpoints `0x3ad10,0x3a34c,0x3a38c,0x3a474,0x1bafc`, frames 0..400.

```sh
# CLI write-trace for descriptor buffers
./target/release/replay3do trace \
  --bios /home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin \
  --disc "<MEDIA-B-D1>.cue" \
  --frames 400 --no-audio --break-pc 0x25a38 \
  --events /tmp/r21b_desc_writes.jsonl --event-limit 200000 \
  --filter breakpoint,memory_write \
  --write-trace 0x1f2970-0x1f29df --write-trace 0x1f14f0-0x1f155f \
  --json
```

## 11. R21-B redeploy3: 0x20/idx3 identify failure trace (0x1bafc chain / 0x291ac)

Scope: evidence only (no product fix). Same pinned BIOS + MEDIA-B-D1 (anonymized). Focus: gate4 (0x3ad10 r0=0x20,r1=3, frame 331) vs gate9 (0x2c,r1=0, frame 332).
Methods: static disasm of $HOME/r20-artifacts/ram-340.bin (D57B900D literal/branch), /tmp harness (core API) confirming 0x29480 hit during gate4, CLI descriptor write-trace (§10).

### 11.1 D57B900D origin (literal + failing branch)

D57B900D literal occurrences in ram-340.bin: 0x1bc34, 0x29490, 0x29cb8, 0x2b8b8, 0x2c1bc, 0x33774.

Runtime hit (gate4, harness): `pc=0x29480` hit 7 times (gate4 identify iterations 3-9), `r4=ctx=0x1f2a00`, `lr=0x1bf68`, `cpsr=0x20000093`.

Function 0x291ac (prologue 0x291ac..0x291c4, epilogue 0x29474/0x29480):
- 0x291c8: `r1 = [ctx+0x40]` (accumulated offset)
- 0x291cc: `r5 = [ctx+0x50]`
- 0x291d0: `r6 = [ctx+0x4c]`
- 0x291d4: `r8 = [ctx+0x36]` (index/type selector)
- 0x291d8..0x291dc: `r9 = [literal@0x28fd0] + r8*16` (table base; literal = 0x35744)
- 0x291e0: `CMP r1,#0` ; 0x291e4: `BLT 0x29480` (error)
- 0x291e8: `CMP r5,#0` ; 0x291ec: `MOVEQ r0,#1; LDMDBEQ` (success if zero)
- 0x291f4: `BLT 0x29480` (error if r5<0)
- 0x291f8: `r0 = [r9+0x0c]` ; 0x291fc: `r7 = r0*r1`
- 0x29200: `r0 = r7 + r5`
- 0x29204: `r1 = [r9+0x4]` (limit)
- 0x29208: `CMP r0, r1` ; 0x2920c: `BGT 0x29480` (**failing bounds check**)
- 0x29480: `LDR r0,[pc,#8]` => loads D57B900D from 0x29490
- 0x29484: `STR r0,[r4,#0x5c]!` stores D57B900D to ctx+0x5c
- 0x29488: `MOV r0,#1` ; 0x2948c: return

Table (literal 0x35744): r8=3 entry @0x35774 => +0x4(limit)=0x8000, +0xc(mult)=0x1. r8=2 @0x35764 => +0x4=0x100000,+0xc=1.

### 11.2 Gate4 (0x20 idx3) per-iteration state (after_ident, 0x3a34c)

| iter | ret | ctx+0x36 (r8) | ctx+0x40 (r1/offset) | ctx+0x50 (r5) | ctx+0x5c | bounds sum r0=r1*r9c+r5 | limit r9+4 | branch |
|---:|---:|---:|---:|---:|---:|---:|---:|---|
| 1 | 0x0 | 0x03 | 0x0 | 0x84 | 0 | 0x84 | 0x8000 | pass |
| 2 | 0x0 | 0x03 | 0xe1 | 0x84 | 0 | 0x165 | 0x8000 | pass |
| 3 | 0xD57B900D | 0x03 | 0x80f3 | 0x84 | D57B900D | 0x8177 | 0x8000 | **BGT taken (0x2920c)** |
| 4 | 0xD57B900D | 0x03 | 0x10105 | 0x84 | D57B900D | 0x10189 | 0x8000 | BGT taken |
| 5 | 0xD57B900D | 0x03 | 0x18117 | 0x84 | D57B900D | 0x1819b | 0x8000 | BGT taken |
| 6 | 0xD57B900D | 0x03 | 0x20129 | 0x84 | D57B900D | 0x201ad | 0x8000 | BGT taken |
| 7 | 0xD57B900D | 0x03 | 0x2813b | 0x84 | D57B900D | 0x281bf | 0x8000 | BGT taken |
| 8 | 0xD57B900D | 0x03 | 0x3014d | 0x84 | D57B900D | 0x301d1 | 0x8000 | BGT taken |
| 9 | 0xD57B900D | 0x03 | 0x3815f | 0x84 | D57B900D | 0x381e3 | 0x8000 | BGT taken |

Runtime-confirmed 0x29480 hits: ident_n 2-8 (corresponding to after_ident 3-9). Descriptor 0x1f2970 remained all-zero; no magic/type2 writes (§10.3).

### 11.3 Gate9 (0x2c idx0, success) comparison (after_ident)

| field | gate4 entry | gate4 iter3 (fail) | gate9 ident (success) |
|---|---:|---:|---:|
| ctx+0x18 | 0x00020041 | 0x00030041 | 0x00070041 |
| ctx+0x34/35/36/37 | 02 02 02 00 | 01 02 03 00 | 02 02 00 00 |
| ctx+0x36 (r8 selector) | 0x02 | 0x03 | 0x00 |
| ctx+0x40 (offset) | 0x0 | 0x80f3 | 0x96 |
| ctx+0x50 | 0x24 | 0x84 | 0x800 |
| ctx+0x4c | 0x001fc420 | 0x001f2970 | 0x001f2970 |
| ctx+0x5c | 0 | D57B900D | 0 |
| desc magic/type | - | zero / b6=00 | 01 5a5a5a5a5a 01 / type=1 |
| desc+0x60 | - | 0 | 1 |

### 11.4 Conclusion (FACT-limited)

- **Failing branch PC:** `0x2920c BGT 0x29480` in `0x291ac`. Condition: `( [r9+0xc]*[ctx+0x40] + [ctx+0x50] ) > [r9+0x4]` where `r9 = *(0x28fd0) + [ctx+0x36]*16 = 0x35744 + r8*16`.
- **D57B900D literal load PC:** `0x29480 LDR r0,[pc,#8]` (literal @0x29490), then `0x29484 STR r0,[r4,#0x5c]` returns error.
- **Why gate4 fails:** ctx+0x36 is 0x03 (table entry limit 0x8000). ctx+0x40 grows across iterations (0xe1 -> 0x3815f) until sum exceeds 0x8000 at iter3 (0x8177 > 0x8000). Identify returns D57B900D and never fills descriptor magic/type.
- **Difference vs successful gate9 (0x2c idx0):** gate9 uses ctx+0x36=0x00 / ctx+0x50=0x800 / ctx+0x40=0x96 and produces valid type=1 descriptor. Gate4 uses ctx+0x36=0x03 / ctx+0x50=0x84 / growing ctx+0x40 and hits bounds error.
- **Descriptor writes:** none (no magic/type2) for gate4/0x1f2970 (§10.3 write-trace).
- **Not explained by this trace:** why ctx+0x36 becomes 0x03 (and ctx+0x40 grows past 0x8000) for 0x20/idx3 in RePlay while Opera identifies successfully (inv4 type2 "opera formatted"/"nvram"). Upstream producer of ctx+0x36/0x40/0x50 for this device/index remains unresolved.

### 11.5 Commands (anonymized disc)

/tmp diagnostic harness (core API breakpoints 0x3ad10,0x3a34c,0x291e4,0x291f4,0x2920c,0x29480; frames 0..400). Static disasm: `python3 scripts/arm-disasm.py --bin $HOME/r20-artifacts/ram-340.bin --base 0 --start 0x291a0 --length 0x120 --endian big`.
