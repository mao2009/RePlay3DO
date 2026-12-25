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
| fixed `1f296771...` | after fix | hit (frame 214), type-2 desc valid | `0x00000000` (frame 812) | `0x284ec` (idle loop `0x284e8-0x284f4`) |
| pinned `22a16ce7...` | after fix | not separately breakpointed (same code path) | `0x00000000` (frame 929) | `0x284f0` (idle loop `0x284e8-0x284f4`) |

Stage reached honestly: **still S5 (Operator idle spin loop 0x284e8-0x284f4) at 3000f** for
both pinned and fixed BIOS. The identify/NVRAM descriptor blocker is removed and the
previous `D13D1014` SWI failure is cleared, but boot does not reach S6/title. No Opera128K
BIOS run was performed (not present in this workspace; fix is BIOS-generic NVRAM init).

## Next blocker / precise next experiment

Remaining blocker (FACT): after fix, SWI 0x10025 returns success (`r0=0`) and 0x25a38 is reached
with `r0=0` (fixed frame 812), yet execution remains in Operator idle loop by 3000f.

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
