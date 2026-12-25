# Phase 2 Round 22 — Lane A ledger (boot breakthrough: identify gating root cause + NVRAM format fix)

Model: `iceman-contributor-free` (worker A). Base: `33015611d959acd45cc6808774728f63dbce5a98`
(`phase2/r22-a-boot`). No other RePlay worktree touched.

Supervisor-preconfirmed (Case 1, not re-proved by this worker): RePlay+fixedBIOS
(`1f296771...`, size 1048576) + MEDIA-B-D1 3000f => PC `0x284f4` Operator idle (S5), same
failure as pinned; Opera+fixedBIOS => game. Same-BIOS comparison valid; BIOS diff excluded
as cause.

## Conditions / inputs (FACT)

| Item | Value |
|---|---|
| Fixed BIOS (Case 1) | `oss-3do-bios` fixed, local path outside repo; sha256 `1f296771115c0b52c78f8eeec0eeeed29a2a3969c81d4e32a82efa6f9635f485`, 1048576 bytes |
| Pinned BIOS | `oss-3do-bios` pinned (`22a16ce7...`), local path outside repo (R21/R19 reference) |
| Disc | MEDIA-B-D1 (owner-managed local pairing; real name/path withheld from repo artifacts) |
| NVRAM | no NVRAM file passed (fresh / zeroed image) for CLI/harness runs |
| RePlay3DO | release `replay3do` built from this worktree |
| Opera reference | `~/work/5do-opera-compare/src/opera-libretro` `dev/replay3do-trace` @ `a2a5859` (read-only reference; no code changes/push) |
| Opera comparison condition | Opera+fixedBIOS (`1f296771...`) per R21-A — separate condition from pinned, but same BIOS as this round's Case 1 |

## Task 1 — RePlay fixedBIOS confirmation (gate4 / 0x20 idx3)

FACT (local /tmp harness, core API breakpoints, fixedBIOS+MEDIA-B-D1, 0..400 frames, no
NVRAM file):

- Gate4 is `0x3ad10` with `r0(dev)=0x20 r1(idx)=0x03 r5=0x001fec10` at frame 214 (fixed BIOS
  timing differs from pinned R21-B frame 331; same gate identity).
- Identify context is `r5=0x001f2a00` (same ctx pointer as pinned R21-B §10.2). Descriptor
  buffer `r7=0x001f2970`.
- `0x1bafc` call #1: `r7=0` (no descriptor), `r1=0x800`, `r3=0x00030041`, `ctx+34..36=02 02 03`,
  `ctx+40=0`, `ctx+50=0x24`, `ctx+5c=0` -> returns `r0=1`.
- `0x1bafc` call #2 (real descriptor): `r7=0x001f2970`, `r1=0 r2=0 r3=0`,
  `ctx+34..36=01 02 03`, `ctx+40=0`, `ctx+4c=0x001f2970`, `ctx+50=0x84`, `ctx+5c=0`.
  Descriptor before identify: all zeros (0x70 bytes).
- `0x291ac` entry (call #2): `r4(ctx)=0x001f2a00 r8(sel)=0x03 r9(table)=0x00035774`
  (`0x35744 + 3*16`), limit `[r9+4]=0x8000`, mult `[r9+0xc]=1`, `ctx+50=0x84`.
- Bounds check at `0x2920c`: iter1 sum `0x84 <= 0x8000` (N=1,V=0 => BGT not taken). **Copy
  path executes**: `0x29410` reached, `0x29428 STRB r0,[r9],#1` executes 0x84 byte stores to
  `0x1f2970..` (dest `r9` increments) reading source words from `r8=0x03140000..` (word
  stride +4).
- After copy, `0x1bafc` returns `r0=1`, `ctx+5c=0`. **Descriptor remains all zeros** (FACT:
  dump at 1bafc return and at 3a34c after_ident shows all-zero 0x70 bytes).
- Walker polls again: `0x1bafc` call #3 has `r1=0x000000e1` (`ctx+40` advanced), copy path runs
  again (sum `0x165 <= 0x8000`), descriptor still all zeros. Calls #4..#10 advance
  `ctx+40` through `0x80f3,0x10105,0x18117,0x20129,0x2813b,0x3014d,0x3815f`; at call #4 sum
  `0x8177 > 0x8000` so `0x2920c` BGT taken and `0x29480` stores `D57B900D` to `ctx+0x5c`
  (then repeats for remaining iterations). Same D57B900D/ctx+0x40 growth pattern as pinned R21-B §11.2.

Comparison vs pinned R21-B (FACT/INFERENCE):
- Same gate/ctx/desc addresses (`ctx=0x1f2a00`, desc=`0x1f2970`), same selector (`r8=3`),
  same table/limit (`0x8000`), same `ctx+0x50=0x84`, same `ctx+0x40` progression and D57B900D
  store at `0x29480`.
- Refinement over R21-B §10.3/11.4 wording ("never filled"): on fixed BIOS the copy loop
  *does* execute (29428 observed) but copies zero bytes because the source NVRAM words read as
  zero; the net effect is identical (descriptor remains zero / no magic). Pinned BIOS is
  expected to be the same mechanism (same unformatted NVRAM) — not re-traced instruction-by-
  instruction in this round, but consistent with identical zero-descriptor outcome.

## Task 2 — 0x291ac deep trace (RePlay, fixedBIOS)

FACT (from the same trace window):

- Entry regs per iteration: see 1bafc/291ac rows above. `r4=ctx=0x1f2a00`, `r5=ctx` at 1bafc
  entry, `r7=desc=0x1f2970`, `r6=0` (call #2+), `r1` carries the progressing offset
  (0,0xe1,0x80f3,...,0x3815f) at 1bafc entry; 291ac sees `r8(sel)=3` from `ctx+0x36`.
- `ctx+0x30..0x5f` (stable across call #2+): `+34=01 +35=02 +36=03 +37=00 +40` grows per
  poll (`0` then `0xe1` then `0x80f3`...), `+4c=001f2970 +50=00000084 +5c=0` (or D57B900D
  after bounds failure store).
- (a) Writer/producer of `ctx+0x36=0x03` / `ctx+0x34/35`: not observed as a direct write in
  this window (value already `01 02 03 00` at gate4 identify entry; `02 02 03 00` at call #1).
  R21-B showed `02 02 02 00` at gate4 entry then `01 02 03 00` on iter3 — mutation happened
  before/around identify, not by 0x291ac. Not re-proven to a single PC in this round.
- (b) Branch selecting copy-path vs poll-continue: `0x2920c BGT 0x29480` (bounds). When not
  taken, execution reaches `0x29410/0x29424-0x2943c` copy loop. The copy loop itself
  (`STRB r0,[r9],#1`, source `LDR r0,[r8],#4`) executes; "no useful descriptor" is caused by
  zero source data, not by a missed branch to 29428.
- (c) Why iter1 does NOT produce a valid descriptor despite sum<=0x8000: the bounds check
  passes and the copy path runs, but source bytes read from NVRAM are all zero (unformatted
  NVRAM). The descriptor therefore remains all zeros (no `01 5a 5a 5a 5a 5a 02` magic / no
  "nvram" id), so the walker rejects it and polls again.

## Task 3 — Opera side (fixedBIOS condition, reference only)

FACT (code/reference inspection, not a new trace capture):
- Opera `opera_lr_nvram.c` loads NVRAM and then calls `opera_nvram_init()` when
  `!opera_nvram_initialized()` (i.e. missing/zeroed/uninitialized image). This formats a
  DiscLabel ("opera formatted" / "nvram", record type 1, 5 sync bytes `Z`, version 2, linked-
  mem blocks) into the NVRAM buffer.
- Opera `mreadw`/NVRAM path returns `NVRAM[(index>>2) & mask]` for 0x03140000 window, same
  word-strided one-byte-per-word scheme as RePlay.
- R21-A (Opera+fixedBIOS, a2a5859 trace) showed 0x29428 byte-copy producing the valid type-2
  "opera formatted"/"nvram" descriptor for inv4 call #2; source is therefore the formatted
  NVRAM bytes.

Not done: extending OPERA_R21_IDENT to log 0x291ac entry/branch PCs on the Opera side. The
root cause was already evidenced by RePlay trace + NVRAM source-address identity + Opera code
reference; no Opera code changes committed.

## Task 4 — Join (differing input / emulator boundary)

FACT:
- Guest copy loop (0x29424..0x2943c): `LDR r0,[r8],#4` / `STRB r0,[r9],#1` copies 0x84 bytes
  from source `r8` (word-strided) to descriptor `r9`. In gate4 call #2, `r8` starts at
  `0x03140000` (`NVRAM_BASE`) and advances by 4 per byte; `r9` starts at `0x1f2970`.
- `0x03140000` is the 3DO NVRAM MMIO window (`NVRAM_BASE`, `crates/replay3do-core/src/bus.rs`).
  RePlay reads return `nvram.read(index) as u32` (one NVRAM byte per word slot) — same
  addressing scheme as Opera.
- Fresh/zeroed RePlay NVRAM (`Nvram::new()` / missing-file load) contained all zeros and was
  not formatted as a 3DO DiscLabel. Therefore reads returned 0 and the copied descriptor was
  all zeros.
- Opera auto-formats uninitialized NVRAM (`opera_nvram_init`), so the same reads return valid
  DiscLabel bytes (type-2 NVRAM descriptor) and identify succeeds.

INFERENCE:
- This is an emulator-side NVRAM initialization defect (missing 3DO DiscLabel formatting for
  fresh/uninitialized NVRAM), not a BIOS difference and not a guest-code bug. It explains the
  same-BIOS fixed/pinned divergence reported as Case 1 (identify gating / no type-2 descriptor).

## Task 5 — Product fix

Fix (minimal, emulator-side, RePlay files only):
- `crates/replay3do-core/src/nvram.rs`: add `is_initialized()`, `format()`,
  `format_if_uninitialized()`; format fresh `Nvram::new()` and uninitialized `load()` images
  with a valid 3DO linked-memory DiscLabel + anchor/free LinkedMemBlocks (Portfolio OS
  `format`/`lmadm` structure; reference: 3DO DiscLabel/LinkedMemBlock spec). Do not mark dirty
  on initialization.

Why justified:
- Proven by reproduction: fixedBIOS+MEDIA-B-D1, fresh NVRAM, 0x29428 copy loop reads
  `0x03140000` and writes zeros -> descriptor remains zero -> D57B900D after poll growth.
- Proven by reference: 3DO NVRAM is a DiscLabel-linked-mem filesystem; Opera (reference
  behavior) formats uninitialized NVRAM. RePlay returned unformatted zeros.
- Negative control (before fix): same run showed all-zero descriptor after copy and D57B900D
  bounds failures (this ledger §Task 1/2).
- After fix: `0x3a474` descriptor dispatch is reached; descriptor at `0x1f2970` contains valid
  type-2 DiscLabel magic (`01 5a 5a 5a 5a 5a 02`) and `nvram` identifier. SWI `0x10025` at
  `0x3fa28` returns `r0=0` (success) for both BIOSes (pinned frame 929, fixed frame 812),
  versus `r0=D13D1014` before (R21-B).

Not done / forbidden: no descriptor fabrication in guest state, no vtable/SWI/signal forcing,
no guest patching, no baseless timing changes.

## Verification (FACT)

Commands/tests run:
- `cargo test -p replay3do-core --lib nvram -- --nocapture` => 12 passed, 0 failed (includes
  new formatting/initialized-file-preserved tests and existing bus/machine nvram tests).
- `cargo build -p replay3do-cli --release` => success.

Boot checks (MEDIA-B-D1, fresh NVRAM, 3000f, trace CLI):

| BIOS | Condition | 0x3a474 dispatch | 0x3fa28 (2nd SWI 0x10025) r0 | 3000f PC |
|---|---|---:|---:|---:|
| fixed `1f296771...` | after fix | hit (frame 214), type-2 desc valid | `0xD13D1014` (frame 812) — corrected §6 | `0x284ec` (idle loop `0x284e8-0x284f4`) |
| pinned `22a16ce7...` | after fix | type2 hit frame 331 (see §6) | `0xD13D1014` (frame 929) — corrected §6 | `0x284f0` (idle loop `0x284e8-0x284f4`) |

Stage reached honestly: **still S5 (Operator idle spin loop 0x284e8-0x284f4) at 3000f** for
both pinned and fixed BIOS. The identify/NVRAM descriptor blocker is removed (type-2 descriptor
now dispatched), but `0x3fa28` SWI `0x10025` still returns `D13D1014` (corrected §6; earlier
`r0=0` claim was a JSON parsing error). Boot does not reach S6/title. No Opera128K BIOS run was
performed (not present in this workspace; fix is BIOS-generic NVRAM init).

## Next blocker / precise next experiment

Remaining blocker (FACT, corrected §6): after fix, 0x25a38 is reached but `r0=0xD13D1014`
(pinned frame 929 / fixed frame 812) and execution remains in Operator idle loop by 3000f.
0x32384 still rejects item `0x001fd5f0` (type@+0x10e==0), same item as pre-fix.

Next experiment (evidence-first):
1. Trace post-0x25a38 control flow on fixed BIOS with formatted NVRAM: confirm 0x33c64 takes
   the non-error path (no BMI to 0x33df0), then capture next failing/idle decision point
   (PC/regs + relevant item/IOReq state) before entering 0x284e8 loop.
2. Compare that state to Opera+fixedBIOS at equivalent semantic point (not frame-matched) to
   identify next diverging input (MMIO/device state / signal / item field).
3. Only then consider a product fix if an emulator-side defect is proven.

## Residual risks / limits

- Did not extend Opera-side 0x291ac branch trace (task 3 instrumentation) beyond existing
  R21-A evidence and code-reference confirmation.
- Did not re-trace pinned BIOS instruction-by-instruction for the copy-loop source (relied on
  same mechanism + post-fix SWI result).
- The formatted DiscLabel comment string differs from Opera's ("RePlay3DO formatted"); magic/
  structure/identifier match the 3DO spec and guest-observed required fields.
- No claim of S6/title reach.

## Files changed (RePlay)

- `crates/replay3do-core/src/nvram.rs` (format uninitialized NVRAM as 3DO DiscLabel; tests)
- `docs/phase2-r22-a-ledger.md` (this ledger)

## 6. Post-fix correction + SWI error trace (supervisor redeploy)

This section **supersedes** the earlier §5 claim that `0x3fa28` returned `r0=0` after the NVRAM fix.

### 6.1 Discrepancy explanation (FACT)

- My earlier "r0=0" report was a measurement error: I parsed CLI JSON as `registers.r0` (key absent) and defaulted to 0. The actual register is `registers.r[0]` (array).
- Supervisor re-run (integration HEAD 914884e, incl nvram fix) showed `0x3fa28` still `r0=0xD13D1014` on pinned+fixed.
- Reproduced in this worktree CLI (same build): pinned BIOS + MEDIA-B-D1, `--break-pc 0x3fa28` => frame 929, `pc=0x3fa28`, `registers.r[0]=0xD13D1014` (`3510439956`), `r1=0x93`, `lr=0x3`, `cpsr=0x20000010`. Fixed BIOS => frame 812, same `r0=0xD13D1014`.
- So the SWI 0x10025 failure is **not** cleared by the NVRAM format fix.

### 6.2 Post-fix failure trace (pinned BIOS, fresh formatted NVRAM, frame 929)

FACT (targeted harness, core API breakpoints 0x3a474/0x3fa28/0x32384/0x25a38):

**(d) Descriptor dispatch count by frame 929 (post-fix):** 2 total.
- #1 frame 331 `r7=0x001f2970` type=0x02 (Task/NVRAM DiscLabel) lr=0x00019fac — valid type-2 descriptor (`01 5a 5a 5a 5a 5a 02`, "RePlay3DO formatted", "nvram").
- #2 frame 336 `r7=0x001f0fd0` type=0x01 (cd-rom) lr=0x00019fac.
Pre-fix (R21-B §10.2) had only type-1 cd-rom dispatch; type-2 Task dispatch is new.

**(c) ALL 0x3fa28 hits in 0..1500f:** 1 hit only.
- hit#1 frame 929 `r0=0xD13D1014` `r1=0x00000093` `lr=0x00000003` `cpsr=0x20000010`.

**(a) 0x32384 decision (frame 929):** `item(r0)=0x001fd5f0 type@+0x10e=0x00 r1=0x001f2990 r2=0x00000000 lr=0x00032828`.
Same failing item address and type byte as pre-fix R21-B §9.1 (`0x001fd5f0`, type 0 -> D57B900D path).

**(b) Deferred-cleanup list at 0x25a38 (frame 929, r0=D13D1014):** head=`0x001f28c0`, sentinel node at `0x1fbc3c`.
- node#0 @ `0x001f28c0` next=`0x001f0f20` prev=`0x001fbc38` item=`0x001f25f0` flags=`0x00000000` name=''
  - item `0x001f25f0`: type@+0x10e=`0x00`, word@+0x10c=`0x00000000`, dispatch+0x78=`0x0003db3c`, dispatch+0x7c=`0x0003ddf0` (Task dispatch).
- node#1 @ `0x001f0f20` next=`0x001fbc3c` prev=`0x001f28c0` item=`0x001f0dc0` flags=`0x00000042` name=''
  - item `0x001f0dc0`: type@+0x10e=`0x08`, dispatch+0x78=`0x000393a8`, dispatch+0x7c=`0x00039be8` (cd-rom).
- node#2 @ `0x001fbc3c` (sentinel) next=`0x00000000`.
Post-fix difference vs R21-B §9.3: Task node (item `0x001f25f0`, dispatch `0x3db3c`) is now present; pre-fix had only the cd-rom node.

**(e) Task/dispatch evidence at 929:**
- RAM word scan (0..3MB) for BE `0x0003db3c`: 2 occurrences at `0x0003a7a4`, `0x001f2a68` (harness word-scan; direct reads also show `0x001f25f0+0x78=0x0003db3c`).
- IOReq item `0x001f1b80` at 929: `+0x5c=0x00000000`, `+0x10e=0x00`.
- Item `0x001fd5f0` (checked by 0x32384): dispatch+0x78/0x7c are `0x00000000/0x00000000`; type@+0x10e=`0x00`.
- Write-trace (0..929, pinned): `0x001f26fe` (Task item 0x001f25f0 type byte) — **no writes observed**. `0x001fd6fe` (item 0x001fd5f0 type byte) — 1 write: frame 336 `pc=0x000329a8` value `0x00` width 1 (SVC).

### 6.3 Interpretation (INFERENCE, bounded)

- NVRAM format fix is real and necessary: it produces a valid type-2 DiscLabel and causes 0x3a474 Task-descriptor dispatch + Task item creation in cleanup list. This removes the pre-fix "no type-2 descriptor / no Task node" condition.
- The remaining D13D1014 is downstream of descriptor dispatch: 0x32384 rejects item `0x001fd5f0` because its type@+0x10e is 0 (unchanged from pre-fix). The newly-created Task item `0x001f25f0` also has type@+0x10e==0 and its type byte is never written.
- Therefore the next defect is not NVRAM formatting/magic; it is in Task item type initialization (or an earlier condition that prevents type assignment) after descriptor dispatch. Not yet proven as an emulator-side MMIO/state defect.

### 6.4 Opera comparison (not run this pass)

Not cheap to reproduce an "equivalent post-fix state" on Opera because Opera already formatted NVRAM; the useful comparison is: on Opera+fixedBIOS, does item corresponding to the 0x32384 check have a non-zero type, and which PC sets it? Existing OPERA_R21 traces do not capture 0x32384/item-type writes. A small local-only Opera trace (break/write-trace on 0x32384 and 0x2a72c/0x329a8 equivalents / item type field) would answer this.

### 6.5 Next experiment (precise)

1. On RePlay post-fix (pinned BIOS): trace the Task-item creation/init path after 0x3a474 dispatch (frame 331) — break on 0x3a474 then step/trace to find where item 0x001f25f0 is allocated and which code should set its +0x10e type; also trace item 0x001fd5f0 creation and why its type remains 0.
2. On Opera+fixedBIOS (local instrument, no push): capture 0x32384-equivalent item/type check and writes to Task-item +0x10e around the same identify/dispatch window to identify the writer PC/value and the condition gating it.
3. Compare writer PCs/conditions: if RePlay never executes the type-set path due to an emulator-observable wrong input (MMIO/register/NVRAM field), fix that input; if guest logic differs for another reason, report evidence.

No further product fix applied in this correction pass (no proven emulator defect for the remaining type-byte issue).

## 7. Task item type init trace (redeploy3)

### 7.1 RePlay (pinned BIOS, fresh formatted NVRAM)

**0x3a480/0x3a490 (type2 init path) — FACT:** both hit frame 331 on type2 dispatch.
- `0x3a480` frame 331: `r0=000406f4 r1(type)=00000002 r7(desc)=001f2970 r8=001f28c0 lr=0003add4`
- `0x3a490` frame 331: same regs (type2 path taken, not 0x3a6bc).

**Task item 0x1f25f0 allocation/init (write-trace 0x1f25f0-0x1f2700, frames 0..400) — FACT:**
- frame 327: cleared by `0x18a80/0x18a84` (svc). frame 331: cleared by `0x14ad8/0x14adc`.
- frame 331 type2 init writes: `pc=0x3a62c off=+0xf8 val=0x20`, `0x3a634 +0xfc=0x03`, `0x3a63c +0x104=0x1`, `0x3a644 +0x108=0x8000`, `0x3a64c +0x10c=0x0` (word), `0x3a650 +0x100=0x001f2a00`, `0x3a698 +0x78=0x0003db3c`, `0x3a6a0 +0x7c=0x0003ddf0`.
- **No writes to +0x10e (type byte), +0x98, +0xe9, or +0x101 in 0..400f.** (+0x101 is byte within +0x100 word write = 0x1f, non-zero.)
- Compare type1 (cd-rom) init: `pc=0x3a584` frame 336 stores word `0x800` to cd-rom item+0x10c (giving type byte 0x08 at +0x10e). Type2 path stores `0x0` to +0x10c (`0x3a64c`) — no non-zero type byte.

**0x329a8 (STRB r1,[r0,#0x10e], type-byte setter) / 0x329b4 alternate — FACT (0..929f):**
- `329A8_HIT#1` frame 336: `item=001fd5f0 r1(val)=00 r2=0000000a lr=00000001 src@[001fd6e3]=00 item+101=00 item+10e(before)=00 [item+98]=001fd520 [[item+98]+54]_w=0000000a _b=00`
- `329B4` hits #1-#26: all for `item=001fd5f0` (frames 336,337,629,630,929) with varying r2/r1; none for 0x1f25f0 or cd-rom item.
- **No 0x329a8/0x329b4 hit ever targeted Task item 0x1f25f0 (or cd-rom 0x1f0dc0).** Only 0x1fd5f0.

### 7.2 Failing item 0x1fd5f0 identity/source chain (FACT)

- 0x1fd5f0 is the 0x32384-rejected item (type@+0x10e==0). Allocation/init: cleared frame 327 (`0x18a80/0x18a84`) and frame 330 (`0x14ad8/0x14adc`); initialized frame 330 by `0x31118/0x32b34..0x32b5c/0x32bcc/0x32bf4/0x32bf8/0x14b70` etc. `pc=0x32bcc` frame 330 sets `[item+0x98]=0x001fd520`.
- `[0x001fd520]` context dump at 0x329a8 hit (frame 336): contains back-pointer `+0x44=0x001fd5f0`, name `"ControlPort"` at `+0x70`, and `+0x54=0x00000020 +0x58=0x0000000a +0x5c=0x00000001` (ControlPort-like context).
- 0x329a8 source: byte loaded from `[item + r2 + 0xe9] = [0x1fd5f0 + 0xa + 0xe9] = 0x1fd6e3` is `0x00` (and was never written non-zero in 0..400f trace). Thus 0x329a8 legitimately (per its logic) stores type 0.

### 7.3 Opera comparison (not executed)

Not extended in this pass (would require local Opera instrument build/run). Existing OPERA_R21 traces do not log 0x3a480/0x3a490 or 0x329a8. Precise next experiment: on Opera+fixedBIOS (local, no push) break/log 0x3a480/0x3a490 and 0x329a8/0x329b4 with same fields (item,r1,r2,source,[item+0x98],[[+0x98]+0x54]) to see whether Opera sets a non-zero type for the corresponding ControlPort/failing item and via which path/value.

### 7.4 Join / conclusion (bounded)

- FACT: type2 Task dispatch/init runs (0x3a490 hit) and creates Task item 0x1f25f0, but type2 init code stores `+0x10c=0` (no type byte) and 0x329a8 is never called for it. cd-rom type1 init stores `+0x10c=0x800` (type 0x08). Task item type@10e remains 0 but 0x32384 is not called on 0x1f25f0 in this window.
- FACT: actual 0x32384 failure is on ControlPort item 0x1fd5f0; 0x329a8 wrote type 0 because source byte `[item+r2+0xe9]` was 0.
- INFERENCE: the remaining blocker is likely a missing/wrong ControlPort item type source (field at item+0xf3 / initialization path around frame 330-336) rather than Task-item type init. Emulator-boundary candidate not proven: need to identify what should set 0x1fd6e3 (or the ControlPort type source) and whether it depends on an emulated device/MMIO/NVRAM field. No product fix applied.
