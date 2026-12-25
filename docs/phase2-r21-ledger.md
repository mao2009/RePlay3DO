# Phase 2 Round 21 — Supervisor ledger (Opera reference trace + boot-cause comparison)

Supervisor: `opencode-go/muse-ember-1.1`. Workers: A/B `opencode-go/iceman-contributor-free`
(explicit, resumed same-model; reuses persisted model, no override possible).
Reviewer: `opencode-go/beam-contributor` (fresh, read-only).
hy4-flash NOT used. Billing strict metering: UNKNOWN.

RePlay base: `2a61e36d8f2c10d8bfdaf07d036429849b223807` (R20 integration).
Opera instrument worktree: `~/work/5do-opera-compare/src/opera-libretro`,
branch `dev/replay3do-trace`, local commits `f08c9af` (baseline checkpoint),
`aab7a38` (bp/watch trace), `0a4736a` (enum trace), `a2a5859` (identify trace).
No Opera push/merge/PR. Owner main checkout `~/src/opera-libretro` untouched.
All comparison runs: MEDIA-B-D1 (anonymized), zeroed NVRAM.

## Conditions (evidence separation)

- RePlay3DO runs: pinned OSS BIOS `22a16ce7...` (1 MiB).
- Opera runs: SEPARATE CONDITION Opera+fixedBIOS `1f296771...` — pinned BIOS
  stalls pre-disc on Opera (BIOS XBUS/DIPIR incompat, prior compare-session
  finding; 15000f static splash, kprint stops at "xbus attached").
  Opera+pinned = BLOCKED_BASELINE (recorded, not substituted).
  Fixed BIOS differs only in boot-ROM XBUS init; disc OS module code identical.
  Opera+fixedBIOS reaches game (15000f, screenshot nonblack=76654 unique=2865
  avg=85.75); trace OFF vs ON identical stats for all three trace gates.

## First semantic divergence (FACT, joined comparison)

1. vtable path identical: `[0x35740]` writers PCs `0x35ec8` (pattern),
   `0x35fd4` (clear), `0x3443c` (install) match on both sides; both SWI
   `0x10025` in the `0x3f758` path return 0 in Opera (4/4 pairs), second
   returns `0xD13D1014` in RePlay.
2. Enumeration divergence at group `0x20`, index 3 (pinner gate4):
   - Opera: identify call #2 at `0x1bafc` with ctx+0x40=0, ctx+0x50=0x84,
     ctx+0x36=3; writer PC `0x29428` byte-copies 0x70-byte type-2 descriptor
     template ("opera formatted"/"nvram", magic `01 5a..5a 02`, W60=0x84);
     returns r0=1; descriptor dispatched at `0x3a474` (type2, twice: inv4/inv16).
   - RePlay: descriptor buffer `0x1f2970` stays zero across 9 poll iterations;
     identify returns 0,0 then `0xD57B900D` x7. Failing branch `0x2920c BGT`
     in fn `0x291ac`: `([table+0xc]*[ctx+0x40] + [ctx+0x50]) > [table+0x4]`
     with table=`0x35744+[ctx+0x36]*16`; for index 3 limit=0x8000, mult=1.
     ctx+0x40 grows 0 -> 0xe1 -> 0x80f3 -> 0x3815f across iterations
     (progress counter); entry ctx+0x36=0x02 mutates to 0x03.
   - Non-Task group `0x20` idx1 polls 9 iterations with type=0 on BOTH sides
     (ctx+0x40 growth values match: 0xe1, 0x80f3, ... 0x3815f) — polling
     mechanism itself is not divergent; idx3 gating is.
3. Downstream (RePlay FACT): no type-2 descriptor -> no Task item ->
   deferred-cleanup lacks Task node (only cd-rom) -> item `0x1fd5f0` type
   byte 0 at `0x32384` -> `0xD13D1014` stored at `0x32440`, propagated to
   IOReq item `0x1f1b80+0x5c` at `0x39e44` (frame 929); second SWI `0x10025`
   returns error; module replies via SWI `0x10012` at `0x33e24`.

## Status

- B4 REFERENCE_TRACE_READY: achieved (Opera GPR/RAM/vtable/enumeration
  captures under labeled fixedBIOS condition; semantic comparison done).
- B3 ROOT_CAUSE: NOT established. Emulator-side producer of the idx3
  identify divergence (why ctx+0x36 starts 0x02 and ctx+0x40 must grow past
  0x8000 in RePlay while Opera copies template immediately) is the next
  target: fn `0x291ac` pre-`0x2920c` gating + who sets ctx+0x34/35/36.
- Product fix: none this round (no proven emulator defect yet; no hacks).
- B1/B2/A: not achieved. D: partial checkpoint with B4.

## Next experiment (exact)

In fn `0x291ac` for 0x20 idx3 iter1 (RePlay) vs Opera call#2: dump regs +
ctx+0x34..0x37 at entry, trace PCs before `0x2920c` to find the branch that
selects copy-path (`0x29428` region) vs poll-continue path; identify the
input field (likely ctx+0x36 writer / a ready flag read from a device
register) whose value differs. Then check that field's emulator producer
(MMIO/CD/NVRAM-device state) in RePlay vs Opera.
