# Phase 2 Round 4 — Operator stop causal analysis (Supervisor)

Author: Supervisor (`opencode-go/muse-ember-1.1`), R4. Worker A (Particle-1:free,
then Nemotron-3-Nano-Omni:free) and Worker A2 (Iceman-Contributor-Free) timed
out with no output; this analysis is supervisor work and is **not** counted as
Worker A output. Evidence: `/tmp/r3-artifacts/` traces (R3) re-examined in R4
with bounded streaming extracts, R3 ledger (`docs/phase2-r3-ledger.md`), and
R4 same-condition reproduction (below). No ROM/BIOS/disc bytes were read into
any model; only numeric trace fields.

## Same BIOS, same disc — comparison validity

- Ours (R3/R4): `oss-3do-bios.bin` sha256 `fe3b89f4…` (R4 verified locally).
- 5DO 930-frame log (`5do930.json`): `biosMd5 390f5e75511dd0fea9931216ea4d3a33`,
  path `~/work/bios-artifacts/oss-3do-bios.bin` — the **same file** (R4 md5sum
  matches). Same disc (Disc 1 identity anonymised). For kernel code the PCs
  *are* comparable: corresponding sites differ by a constant +8 in 5DO
  (`0x21eb0`/`0x21eb4` vs ours `0x21ea8`/`0x21eac`; DMA completion
  `0x2a730` vs `0x2a72c`, +4), giving a semantic PC mapping (Round 5
  correction; see `docs/phase2-r5-operator-analysis.md`). Equal frame numbers
  or cause bits alone do not establish the same FIQ invocation.
- R4 reproduction at `0e31df1` (DMA8 byte-exact refactor): 812 frames end at
  PC `0x284e8` mode `usr`, `cpu_swi=158`, `cpu_undefined=0`, `xbus_dmas=12`
  (`/tmp/r4-artifacts/run812.json`) — matching the R3 baseline watch-stop at
  frame 812 (`cpu_swi=158`, `xbus_dmas=12`). The DMA8 refactor preserves
  aligned-length behaviour; the stop is unchanged.

## Proven facts (trace + code)

1. **Spin word has no kernel writer in ours.** Streaming count over
   `spinflag.jsonl` (frame 850 run): writes to `0x360cc` (the spin task's
   stack word, r13=`0x360cc`) occur **only** from PC `0x284f0` (the spin
   loop's own `str`), 183,859 times, always value 0 after the first
   iteration. No FIQ-handler or kernel writer to that address exists in the
   trace. Exit therefore requires a context change (different task stack /
   mode on FIQ return), not a data write to that word.
2. **FIQ is delivered repeatedly and returns to the spin.** `int-850.jsonl`:
   1,474 FIQ events, frames 209–849; causes `0x209`×685, `0xb`×641,
   `0x109`×97, `0xd`×51. Cause bits decode (CLIO INT0 map in
   `crates/replay3do-clio/src/lib.rs:142-158`) as combinations of VINT0(0),
   VINT1(1), CDROM(2), timer15→bit3, timer5→bit8, timer3→bit9. Every cause
   includes bit 3 (timer 15 expiry, `raise_interrupt(1 << (10 - (i>>1)))`
   for odd i=15, lib.rs timer_scan).
3. **Bit 3 pending is also normal in 5DO.** `5do-fiq400.txt` requests include
   `0x809`, `0x889`, `0xd`, `0x8d` — all with bit 3 set. Guest INT0 mask
   `0xe0000206` (bits 1,2,9,29,30,31) excludes bit 3 in both, so the kernel
   FIQ handler evidently does not dispatch on bit 3 and does not clear it
   via the masked path. **Bit3-pending alone is not the divergence**
   (counterexample: 5DO reaches the OS shell with bit 3 routinely pending).
   The masks are not identical, however: 5DO's handler mask is predominantly
   `0xe0000a06`/`0xe0000b06` (bit 11 AudioFIQ enabled from frame 109), while
   ours stays `0xe0000206`/`0xe0000306` (bit 11 never enabled); see
   `docs/phase2-r5-operator-analysis.md`.
4. **Timer 15 expiry is perpetual in ours.** INT0 bit 3 appears in 100% of
   FIQ causes above. In our CLIO, timer expiry sets pending every scan
   until the guest writes INT0_CLEAR for that bit (`poke` REG_INT0_CLEAR,
   lib.rs:352-355); a guest that never unmasks bit 3 never clears it, so it
   re-asserts at timer15 rate forever. This matches 5DO behaviour (3), so
   it is a shared steady state, not a divergence — but it means FIQ-entry
   *rate* is dominated by timer15-independent sources in both.
5. **Bit29 (XBUS DMA) and bit31 (INT1 summary) are distinct; both are present
   in 5DO and in post-DMA8 RePlay3DO.** Round 5 correction to this item:
   `0x20000000` is **bit 29** (`INT_XBUS_DMA`, XBUS DMA completion), not bit 31;
   `0x80000000` is **bit 31** (`INT0_SECONDARY`), a derived read-time summary
   of INT1 pending, not a raw INT0 source. In `5do-fiq400.txt`,
   `0x20000089`/`0x20000009` are **461 of 3,310 requests with bit 29 set**
   (249 + 212, PC `0x2a730`, XBUS DMA completion), while true bit31 lines
   number **301** (299 requests + 2 entries, all `reason2=0x00000001`, MADAM
   DMA8 INT1 bit 0). FiveDo `reason1` is the raw CLIO INT0 pending register
   `_registers[0x40]` sampled at FIQ request/entry (so bit31 appears there as
   the maintained INT1 summary); RePlay3DO's equivalent observation is
   `peek(REG_INT0_PENDING)` at handler PC `0x21ea8`, whereas the debugger
   `cause` field is `peek_raw(0x40) | (peek_raw(0x60) << 8)` and omits bit31.
   Separating observation families: **pre-DMA8** RePlay3DO traces already show
   bit29 XBUS DMA pending/clear (52 `0x40` reads, 26 `INT0_CLEAR`
   `0x20000000` in `clio-int.jsonl`) but bit31 absent because INT1 was not yet
   implemented; **post-DMA8** (`06ed749` onward, `mmio400.jsonl`) shows bit31
   summary (190 `0x40` reads, 188 INT1 handler dispatches) as well as bit29,
   while the frame-812 stop is unchanged. INT1/bit31 and XBUS DMA/bit29 are
   therefore **refuted as the sole cause** (R3, re-confirmed by unchanged R4
   stop). Full recount and definitions: `docs/phase2-r5-operator-analysis.md`.
6. **Item-table chunks: effect, not cause (CR-R3-09).** R3 write-trace:
   chunk table `0x26bc0..` receives one post-init store (frame 210,
   PC `0x19d80`, chunk0=`0x1ffc00`); entries 1/2 are never written through
   frame 1000 in ours, while 5DO shows 3 chunks. The writes that would
   populate entries 1/2 belong to a later init stage that runs only after
   the blocked OpenFolio/send completes. Classification: downstream
   **effect** of blocked progress (PROVEN that the later stage never runs
   in ours; the exact 5DO write PCs are not in the available 5DO traces —
   UNKNOWN at PC level).

## Causal chain, ours vs 5DO (status per link)

| Step | Ours | 5DO | Status |
|---|---|---|---|
| Boot ROM → Portfolio → Operator task starts | reached (R2/R3) | reached | PROVEN both |
| OpenFolio SWI `0x10024` issued (frame ~215 ours) | PROVEN (`swi-1000.jsonl`, R3) | — | PROVEN ours |
| Send to PrivServer completes | never (spin `0x284e8`, no SWI 220–812) | completes (shell by f400) | PROVEN divergence point (latest possible) |
| FIQ handler entered | 1,474× by f849, returns to spin | 2,028 entries by f400 (`5do-fiq400.txt`) | PROVEN both enter FIQ |
| Handler switches task / wakes PrivServer | never observed (spin word never written by kernel; same task resumes) | must occur (shell reached) | divergence inside handler dispatch — exact branch UNKNOWN |
| INT1/DMA8 + XBUS DMA FIQ bits | bit29 in all runs; bit31 summary only after R3 (`06ed749`), still spins | bit29 (461) and bit31 (299) requests in `5do-fiq400.txt` | REFUTED as sole cause (R5 bit29/bit31 correction) |
| Timer15 bit3 pending | always pending, masked out | also routinely pending | REFUTED as sole cause (shared state) |
| Item-table entries 1/2 | never written | written | EFFECT of blocked stage (above) |

## First causal divergence

UNKNOWN at instruction level, bounded to: **inside the kernel FIQ handler's
dispatch on return** — the handler runs in ours (proven by FIQ entries and
returns to `usr` mode, cf. `chunk-writes.jsonl` exception_return events
`fiq→usr` through frame 999) but never performs the task switch / PrivServer
wakeup that 5DO's handler performs for the same cause classes. Candidate
inputs to that branch, in order: (a) a pending source the handler tests that
we deliver with different mask/pending state at handler-read time (not at
raise time); (b) timer-count/compare state read by the handler (our timer
scan timing vs reference `opera_clio_timer_execute` — scan period derived
from `REG_TIMER_DELAY` slack, lib.rs:525-535; a wrong slack/scan phase
changes *when* timer bits assert relative to handler reads); (c) SPSR/banked
register state on FIQ entry/return in our CPU (handler sees different
saved context and decides "nothing to switch").

## Discriminating next experiment (exact)

In ours, trace one FIQ invocation at handler entry during the spin window
(frames 220–812): record handler PCs, every INT0/INT1 pending+mask **read**
value inside the handler, timer count/control reads, and CPSR/SPSR/r13_usr
on return. Under hypothesis (a) a handler read returns a value differing
from 5DO's same-cause request reason (`5do-fiq400.txt` gives reason1 per
request; pair by cause bits, not frame). Under (b) timer reads differ by a
constant phase while pending reads match. Under (c) pending/timer reads
match but SPSR/r13_usr on return equals the spin task's instead of a
switched context. Each outcome selects a different product fix; none
justifies forcing interrupts, PC, error values, or wakeups.

No product-code change is justified by current evidence beyond R3's DMA8/INT1
implementation; specifically, unmasking bit 3, injecting a PrivServer wakeup,
or writing the spin word would be uncaused hacks and are rejected.

## Round 5 correction note

The bit29/bit31 distinction, `reason1` definition, pre-/post-DMA8 separation,
and equivalent-observation recount above are corrected in
`docs/phase2-r5-operator-analysis.md` (CR-R4-09/10/11). The first **causal**
divergence remains UNKNOWN at instruction level (inside the kernel FIQ
handler's dispatch/return during the OpenFolio send); no product-code fix was
justified or applied in Round 5.
