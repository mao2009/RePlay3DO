# Phase 2 Round 19 — Lane A ledger (boot blocker causal + error decode)

Model: `opencode-go/hy4-flash` (worker A). Base: `533065e3e000a186689aa15527d7b04168ea7588`,
worktree `/tmp/r19s19/a-boot`, branch `phase2/r19-a-boot`. No other worktree or PR19 touched.

## Inputs and provenance

| Item | Identity |
|---|---|
| Pinned BIOS | `oss-3do-bios` `72caebf`, sha256 `22a16ce7...`, at `/home/loach/src/oss-3do-bios-r19/build/oss-3do-bios.bin` |
| Disc | MEDIA-A-D1 (owner-managed; not present locally). Local reproduction used MEDIA-B-D1 (prior R20 local evidence pairing; real name withheld), sha256 of cue/bin not published |
| 5DO reference | 1.27.0 PC/CPSR/INSN trace `$HOME/work/r26-run/5do_stop32824.txt` (same pinned BIOS + MEDIA-B-D1), plus `$HOME/work/r26-run/5do_ram930_be.bin`, `5do_ram32824.bin` (LE, byte-swapped per 4-byte word before comparison) |
| RePlay3DO | release `replay3do` built from this worktree HEAD (`533065e`), `crates/replay3do-cli` |
| Kernel RAM image | `$HOME/r20-artifacts/ram-340.bin` (BE, 3 MiB; code at 0x0..0x40000), disassembled with `scripts/arm-disasm.py` |

BIOS/media trace was run **only** with this already-locally-configured pinned BIOS + MEDIA-B-D1 pairing;
MEDIA-A-D1 traces were not re-acquired locally and are cited from repo docs only.

## 1. Formal decode of `0xD13D1014` (FACT vs INFERENCE)

All addresses are guest kernel DRAM (BE word order), decoded from the pinned BIOS boot RAM image.

### FACT — generating instruction, function, branch, store

* `0x32250: d13d1014` is a compile-time literal in the kernel's status-code pool. The same constant
  also appears at `0x2d4fc` and `0x2f484`; the `0xD13D1004..0xD13D1019` family are status literals
  used throughout the `0x2d000..0x32500` kernel region.
* Function `0x32384` (item-state / message-status dispatcher):
  * `0x32384: e5d0210e LDRB r2, [r0, #0x10e]` — item type byte
  * `0x32388: e2423001 SUB r3, r2, #0x1`
  * `0x3238c: e51f2144 LDR r2, [pc, #-0x144]` — loads `0xD13D1014` from `0x32250`
  * `0x32390: e3530016 CMP r3, #0x16`
  * `0x32394: 908ff103 ADDLS pc, pc, r3, lsl #2` — 23-entry jump table for types 1..0x17
    (types 2,3 return via `0x3239c/0x323a0 MOV pc,lr`; other entries load sibling `0xD13D10xx`
    literals from `0x3155c`, `0x32400`, `0x32410`, `0x32250` and store them to `[r1+0x5c]`).
  * `0x32398: ea000028 B 0x32440` — **out-of-range default arm**, taken when
    `r3 = type-1 > 0x16` unsigned, i.e. type byte `0` (zeroed/uninitialized item) or `>= 0x18`.
  * `0x32440: e5a1205c STR r2, [r1, #0x5c]!` — stores `0xD13D1014` into the reply/status block at
    `[r1+0x5c]`; `0x32444 MOV pc,lr` returns.
* Caller `0x32448` (item state machine, dispatch by `[r4+0xff]`): case 0xc is `0x32818`:
  `0x32818 LDRB r1,[r4,#0x109]; 0x3281c TST r1,#0x10; 0x32820 MOVNE r1,lr;
  0x32824 BLNE 0x32384`. `r0 = r4` is the item; `r1` is the continuation/reply pointer passed by
  the caller of `0x32448`. `0x32828 STRB r5(0xb),[r4,#0xff]` advances the state afterwards.
* Therefore `0x32440` is the **store site**, `0x3238c` is the **generating load**, and
  `0x32394`/`0x32398` are the **branch** that selects `0xD13D1014`; the semantic condition is
  `[item+0x10e]` outside `1..0x17` (observed `0`).
* `0x329a8: e5c0110e STRB r1,[r0,#0x10e]` is the kernel write that sets `[item+0x10e]` from
  `[r0+r2+0xe9]` (in `0x328d8`, `r2 = [[item+0x98]+0x54]`), i.e. a class/template type byte.

### FACT — `0xD556F101` and the port retry chain

* `0x25b0c: d556f101` is a literal loaded only into `r12` at `0x25a3c` and `0x25a7c` inside
  `0x25990` (message-send entry), and compared via `TEQ r0, r12; BNE 0x25abc` after each of the
  first two `0x25818` calls. It is also used as a failure status literal at `0x3a4ec` (loaded at
  `0x3a298` in device enumeration `0x3a194`), `0x3bb28`, etc.
* `0x25990` formats three port-name strings from literals at `0x25afc` (`"$%ss/%s.priv%s"`),
  `0x25b10` (`"$%ss/%s.%s"`, NonPrivServer) and `0x25b1c` (`"$app/%ss/%s.%s"`) via `0x25d5c`,
  then calls `0x25818` with `r1=0x20, r2=1` (privileged), `r2=0` (nonprivileged), `r2=0` (app).
* `0x25818` resolves the cached PrivServer item ID at `0x26bb4` (`*0x26bb4 = 0x1b` in both ours
  and 5DO), with literal names `"PrivServer"` (`0x2586c`) and `"NonPrivServer"` (`0x25960`).
  KI-039's cached `0x1b` is thus an item ID, matching the owner-task port object `0x1feee0`.
* Overflow/length limit: `0x25e08` is `strlen`; names longer than `0x40` return the `0xD57B900E`
  literal at `0x25af8` (`0x259c4 LDRHI`).

### INFERENCE (not confirmed by an independent 3DO OS spec)

* `0xD13D1014` is the kernel's generic **invalid item type / bad item status** (default arm of
  `0x32384`), not a folio-loader-specific error. `0xD556F101` is the generic **retry/next-port
  (port unavailable)** sentinel that drives the PrivServer → NonPrivServer → app fallback.
* The official 3DO OS names for these constants were not established; all names above are
  descriptive of the guest code's behaviour.

### Reconciliation with R19A-05 / R26 / R27 docs

* Docs' "PrivServer returns `0xD556F101`, NonPrivServer returns `0xD13D1014`" describes the
  *retry loop* of `0x25990`, but at this HEAD and locally configured pairing the **first**
  `0x25a34` (`r2=1`, PrivServer) send already returns `0xD13D1014` at `0x25a3c`
  (`r0=0xd13d1014`), skipping the `0xD556F101` retry branch. The `0xD556F101` branch was not
  exercised by this invocation. This is a measured difference in invocation/state, not a
  contradiction of the formal decode.
* Docs' "`0x32824` r1 bit4 difference" is not a stable first divergence: at the `0x32824`
  invocation captured in `5do_ram32824.bin`, `[item+0x10e]` is `0` in **both** emulators, and
  `r1=0xE3` (bit4=0) in 5DO. The item type byte is not the differentiator at that PC.

## 2. Backward causal trace and first SEMANTIC divergence vs 5DO

New discriminating angle: **the privileged-port send continuation `0x20bbc → 0x25990 →
0x25818 → 0x20fb4 → 0x21104 → 0x22c90` at the same semantic call site** (not frame numbers, not
VCNT/poll/timing, not free-list/entry-base, not the R17 B-guard which R17 falsified).
This is upstream of the `0x3d4a0`/`0x3d508` item-list divergence and of the `0x32824` error store.

### FACT — ours (release build, pinned BIOS, MEDIA-B-D1, GPR-annotated `--instructions`)

1. `0x20bbc BL 0x25990` with `r0="folio"` (`0x20bdc`), `r1="Operamath"` (`0x28b9c`), `r2=0x104`
   at frame 332; `0x25990` formats `"$%ss/%s.priv%s"` at `0x25a20 BL 0x25d5c`.
2. `0x25a34 BL 0x25818`: `r0=0x1f25a8` (message block), `r1=0x20`, `r2=1` (privileged).
3. `0x25818` resolves `*0x26bb4 = 0x1b` (PrivServer ID) → port object `0x1feee0` (owner task
   `0x1a`, completion signal `0x100`); `0x1a760` allocates message item ID `0x4b` → `0x1f1d50`.
   Then `0x25920 BL 0x20fb4` with `r0=0x1b, r1=0x4b, r2=0x1f25a8, r3=0x20`.
4. `0x20fb4`: `0x1a04c` resolves port object `0x1feee0` and message item `0x1f1d50`;
   `[0x1f1d50+0xb]=0xb8`, `[0x1f1d50+0x34]=0x49` matches `[0x1f2688]=0x49`;
   `0x19ab4` returns `1`; `0x210a0` → `0x210ec` → tail-branch `0x21104`.
5. `0x21104`: enqueues message at `0x1fef08`, `0x21184 BL 0x25b9c` (memcpy `0x14614`),
   `0x21190..0x211a4` loads `r0=0x1ff840` (loader TCB for task `0x1a`) and `r1=0x100`
   (port completion signal from `[0x1feee0+0x24]`).
6. At `0x211a8 B 0x22c90` (frame 332 dump): TCB `0x1ff840` has pending `[+0x30]=0x00000000`,
   wait mask `[+0x34]=0x00000008`, `[+0x38]=0x000003ff`; message `[0x1f1d50+0xb]=0xb8`.
   `0x22c90` (AddWaitSignal) ORs in `0x100` → wait mask `0x108`; this request **suspends**.
7. `0x25a38`/`0x25a3c` (return from `0x25a34`) is reached only at frame 929, via continuation
   `0x2597c → 0x25984 → 0x25988 → 0x25a38` with `r5=r0=0xd13d1014` popped from the saved frame.
   `0x25a3c` compares `r0` with `0xd556f101`, takes `BNE 0x25abc`, `CMP r7,#0; BLT 0x25b2c`
   → `OpenFolio` returns `0xD13D1014` (frame 929), stored earlier at `0x1F2A5C` by `0x32440`.
   `0x25934`/`0x25948` (message dispatch to the server port handler) are never reached for this
   request. Downstream: signal `0x100` never arrives at TCB `0x1ff840`, SWI `0x10025` (DoIO) at
   `0x3fa24` never returns, deferred-cleanup list lacks the Task node at `0x3d4a0`/`0x3d508`
   (R15/R16), shell never starts.

### FACT — 5DO normal path at the same semantic call site

From `$HOME/work/r26-run/5do_stop32824.txt`, `0x20bbc BL 0x25990` (line 221351) →
`0x25a34 BL 0x25818` (line 222199) → `0x258a0` BGE not taken, `0x258c0` BPL not taken,
`0x25920 BL 0x20fb4` (line 224783) → `0x21028..0x21044` takes the **same** path
(`tst r0,#8` nonzero → `0x19ab4` → `0x210a0` → `0x210ec` → `0x21104`) →
`0x21184 BL 0x25b9c` → `0x211a0 LDR r1,[r5,#0x24]!; 0x211a8 B 0x22c90` →
**`0x22c90` returns and `0x25924 MOVS r5,r0` is non-negative (line 225102)** →
`0x25928 BPL` → `0x25934 BL 0x2187c` and `0x25948 BL 0x25b9c` dispatch the message to the
port handler, leading to the server task signalling `0x100` and the shell starting (frame 220
per `docs/integration-round26.md` §5.1).

### First semantic divergence (statement)

**At the same privileged-port send continuation (`0x21104`/`0x22c90` → `0x25924`),
RePlay3DO's `0x25818` suspends the caller task instead of returning synchronously to
`0x25924` and dispatching the message to the PrivServer port handler (`0x25934`/`0x25948`).**
The first concrete differing architectural state measured at the divergence point is the
caller TCB `0x1ff840` wait/pending state (`pending=0x0`, `wait mask=0x8` → `0x108` with signal
`0x100` awaited and never satisfied) together with the absence of the `0x25948` server-port
dispatch. This is a semantic (state/control-flow) divergence, not a frame-number or timing
claim. `0xD13D1014` at `0x32440`, the `0x1F2A5C` error word and the `0x3d4a0` item-list
divergence are all downstream consequences.

### INFERENCE / open gap

The 5DO local trace has PC/CPSR/INSN but no GPRs, so the exact differing byte in the
`0x22c90`/scheduler state (e.g. TCB `[+0x30]` pending signal or port handler readiness) at the
*same* invocation is not yet measured on the 5DO side. No concrete emulator defect
(`crates/<file>:<line>`) was proven: the divergence so far is guest-internal kernel state whose
emulator-side producer (MMIO/CD/XBUS/CPU exception) is unisolated. **No product fix applied**;
forcing the SWI return, fabricating a descriptor/port, guest patching or timing tweaks are
forbidden by the mission.

## 3. Hypotheses status

| ID | Hypothesis | Status |
|---|---|---|
| H-A | PrivServer send suspends because server task / port handler never signals `0x100` (server not ready) | Leading; consistent with TCB `0x1ff840` pending=0, wait mask=0x108, `0x25948` never reached; emulator cause unproven |
| H-B | `0xD13D1014` is caused by a zero `[item+0x10e]` unique to ours at `0x32824` | REFUTED as first divergence: type byte `0` in both `5do_ram32824` (byte-swapped) and ours at `0x1fd5f0`; `r1=0xE3` (bit4=0) in 5DO |
| H-C | `0xD556F101` port-not-found on PrivServer is the first divergence at this HEAD | NOT REPRODUCED here: first `0x25a34` returns `0xD13D1014` directly; `0xD556F101` sentinel branch not taken |
| H-D | Emulator CLIO/CD/XBUS/FIQ or CPU exception defect causes the server task not to run | UNPROVEN; no differing emulator input isolated |
| Falsified prior | free-list, entry-base, R17 B-guard, CD pacing / `ROM_FETCH_CYCLES`, naive AudioFIQ, `0x32824` r1 as sole cause | Not repeated in this round |

## 4. Next discriminating experiment (exact, no product changes)

Command (RePlay3DO, pinned BIOS + anonymized MEDIA-A-D1 or the locally configured MEDIA-B-D1):

```sh
replay3do trace \
  --bios <oss-3do-bios sha256 22a16ce7...> --disc "<MEDIA-A-D1>.cue" \
  --frames 1000 --no-audio \
  --break-pc 0x211a8 \
  --instructions /tmp/r19a-211a8.txt --instruction-limit 200000 \
  --instruction-byte-limit 268435456 \
  --events /tmp/r19a-211a8.jsonl --event-limit 200000 \
  --filter breakpoint,swi_call,swi_return,exception,exception_return,mode_change,fiq,timer,write \
  --write-trace 0x1ff840-0x1ff87f --write-trace 0x1feee0-0x1feeff \
  --dump-addr 0x1ff840 --dump-len 64 \
  --json
```

Watched addresses / expected values at `0x211a8` (verified to stop at frame 332 on the
OpenFolio invocation with this command; no `--break-pc` on `0x32824` or frame-number matching):

| Address | Field | Ours (measured) | 5DO expected at same semantic point |
|---|---|---|---|
| `0x1ff840+0x30` | TCB signal pending | `0x00000000` | should contain `0x100` if server replied before wait |
| `0x1ff840+0x34` | TCB wait mask | `0x00000008` → `0x00000108` after `0x22c90` | `0x108` (wait installed; satisfied without suspend in normal path) |
| `0x1feee0+0x1c` | port owner task ID | `0x0000001a` | `0x0000001a` |
| `0x1feee0+0x24` | port completion signal | `0x00000100` | `0x00000100` |
| `0x1feee0+0x2c` | port object field (watch `0x25948` `[r8+0x2c]` dispatch) | `0x00000000` at `0x211a8`; `0x25948` never reached | valid server-port handler invoked at `0x25948` |
| `0x1f1d50+0xb` | message item flags | `0xb8` | compare from 5DO RAM at same invocation |
| `0x1fd5f0+0x10e` | item type byte | `0x00` at `0x32824` | `0x00` (already measured; not the differentiator) |
| `0x1F2A5C` | stored error | `0xD13D1014` | not written |

Expected per hypothesis:

* **H-A (server not ready / no signal `0x100`)**: ours `0x1ff840+0x30` stays `0` after
  `0x22c90`, `0x25948` (server-port dispatch) never executes, `0x25a38` resumes only with
  `0xD13D1014`; 5DO at the same call executes `0x25948` and subsequently `0x22ab0`
  SendSignal(`0x100`) to TCB `0x1ff840`, satisfying the wait.
* **H-D (emulator HW input defect)**: a CLIO/CD/XBUS/FIQ difference must precede `0x211a8`
  and feed the server task's readiness; `--events` + `--write-trace` must show it.

Negative control:

1. Run the same command on 5DO (`FiveDo.Cli trace <disc> --bios <pinned> --frames 0
   --trace-frames ...`) with a GPR-annotated script at `0x211a8`, and confirm `0x25924` is
   reached with `r0 >= 0` and `0x25948` executes; 5DO must NOT produce `0xD13D1014`.
2. In ours, `--value 0xD13D1014 --value-register r0` must still stop at `0x25a3c` with
   `r0=0xD13D1014` and `r12=0xD556F101` (control confirming the error store is unchanged).
3. Prior negative controls already recorded in `docs/integration-round26.md` §5.1 and
   `docs/round27-operator-analysis.md`: 5DO reaches the shell with `--cd-speed 1x` and `2x`
   (CD pacing rejected), `xbus_dma_underruns = 0`, disc sectors at `0x40f00` byte-identical,
   and `ROM_FETCH_CYCLES = 4` reproduces the failure (timing variant rejected).

What the 5DO observation settles: GPRs and RAM at 5DO's `0x211a8` determine whether the first
differing input is the TCB pending signal `0x100` / port handler vector (H-A) or an upstream
hardware event feeding server-task creation (H-D). If 5DO has `pending & 0x100 != 0` and ours
has `0`, the divergence is isolated to the server-side signal producer; if both have `0` and
ours suspends while 5DO does not, the divergence is in the scheduler/wait continuation and
must be traced to the differing hardware input before any fix is justified.

## 5. Tests, quality gates, model

* `cargo test -p replay3do-cli`: 0 tests, 0 failed (targeted crate only; no product code touched).
* `cargo fmt --all -- --check`: PASS. `git diff --check`: clean.
* Product code changed: **none**; no regression test added (no proven emulator defect).
* Model used: `opencode-go/hy4-flash`; no paid fallback, no GPT Luna.
