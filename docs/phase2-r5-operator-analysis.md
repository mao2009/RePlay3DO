# Phase 2 Round 5 — Interrupt / FIQ causal analysis (CR-R4-09/10/11)

Author / runtime: `opencode-go/hy4-flash` (`PI_MODEL=hy4-flash`, `PI_PROVIDER=opencode-go`,
verified via env). Independent Orca child worktree `mao2009/r5-a-interrupt`, HEAD
`8eaa1c3` (main/r26 integration lineage). Analysis target: `mao2009/RePlay3DO`
PR #19 branch `phase2/r3-supervisor`, baseline HEAD
`ea0963726644bc8b8dc2788d10f729ad8f282ab8` (read via `git show`; **not** edited).
All work is local: no BIOS, ROM, or disc bytes were transmitted or copied;
reference emulator source was read locally for register definitions only and no
comparison-emulator code was copied into this repo. No product-code change was
made (see §4).

## 1. CR-R4-09 — bits 29 and 31, and the meaning of `reason1`

The R4 analysis (`docs/phase2-r4-operator-analysis.md:55-56`, baseline `ea09637`)
states that `5do-fiq400.txt` reasons `0x20000089` and `0x20000009` have
"bit31 set, 461 of 3,310 requests" and that these are INT1-summary requests.
**That is wrong: `0x20000000` is bit 29, not bit 31.** `0x80000000` is bit 31.

| Bit | Value | Definition (FiveDo / Opera / RePlay3DO) |
|---|---|---|
| 29 | `0x20000000` | XBUS DMA completion. FiveDo `Clio.cs:1509 GenerateFiq(1u << 29, 0)` (`fiq=29`); Opera `opera_clio.c:449 opera_clio_fiq_generate(1<<29,0)`; RePlay3DO `crates/replay3do-clio/src/lib.rs:156 INT_XBUS_DMA = 1 << 29`, raised by `crates/replay3do-core/src/bus.rs:47,601` (`CLIO_FIQ_XBUS_DMA`). |
| 31 | `0x80000000` | Derived INT0 secondary summary of INT1 pending. FiveDo `Clio.cs:714-716` ORs `0x80000000` into `_registers[0x40]` when `_registers[0x60] != 0`; Opera `opera_clio.c:359,818-820` masks bit31 out of `0x40` writes and synthesizes it on `0x40` read from `(regs[0x60] & regs[0x68])`; RePlay3DO `clio/src/lib.rs:157-158,298-303,640-643` matches Opera. It is **not** a raw INT0 source and cannot be latched by `raise_interrupt`. |

Decode of the two values (plus bit 3 = timer15, bit 0 = VINT0):

* `0x20000089` = bit29 (XBUS DMA) + bit7 (timer7) + bit3 (timer15) + bit0 (VINT0).
* `0x20000009` = bit29 (XBUS DMA) + bit3 (timer15) + bit0 (VINT0).
* Neither has bit31 set. All 461 lines (`249` of `0x20000089` + `212` of `0x20000009`)
  are `kind=request` lines at PC `0x2a730` (our DMA completion PC `0x2a72c`),
  i.e. XBUS DMA completion requests, *not* INT1-summary requests.
* True bit31 lines in `5do-fiq400.txt`: **301** (`299` requests: `190 × 0x80000009`
  + `109 × 0x80000089`, plus `2` entries), all with `reason2=0x00000001`
  (MADAM DMA8 INT1 bit 0; FiveDo `Madam.cs:730 GenerateFiq(0, 1)`) at PC `0x33124`.

**Is `reason1` raw INT0 pending or transformed?** In FiveDo's `--fiq-trace`
(`/tmp/5do-src/src/FiveDo.Clio/Clio.cs:746-764`, `FiveDo.Core/Models/InterruptTelemetry.cs:10-26`,
`FiveDo.Cli/Program.cs:796-808`), `reason1` is `ActiveReason1 = _registers[0x40]`
sampled by `EvaluateFiqRequest()` on the false→true transition of `NeedFiq`
(level-triggered coalescing), and again at vector entry for `kind=entry`.
`reason2` is `_registers[0x60]` (INT1 pending). So `reason1` is the **raw CLIO
INT0 pending register value at that observation point**, not a raise-time delta
and not mask-gated; because FiveDo maintains bit31 in `_registers[0x40]` from
INT1 pending, bit31 *is* present in `reason1` as a derived summary. RePlay3DO's
debugger `cause` (`ea09637:crates/replay3do-core/src/debugger.rs:1836-1839`) is
`peek_raw(REG_INT0_PENDING) | (peek_raw(REG_INT1_PENDING) << 8)` — a synthetic
composite that intentionally omits bit31; the equivalent RePlay3DO observation
to FiveDo's `reason1` is `peek(REG_INT0_PENDING)` at the guest handler's INT0
read (`0x40` at PC `0x21ea8`), which does include the transformed bit31.

Consequence: R4's statement "5DO FIQ includes INT1-summary (bit31) requests;
ours (pre-DMA8 trace) do not" rests on a bit misidentification and on comparing
a pre-DMA8 trace. Pre-DMA8 ours already raised and cleared bit29 XBUS DMA
(`clio-int.jsonl`: 52 `0x40` reads with bit29, 26 `INT0_CLEAR` writes of
`0x20000000`); post-DMA8 ours also produces bit31 summary (190 `0x40` reads,
188 handler INT1 dispatches in `mmio400.jsonl`). Both bit29 and bit31 are
therefore **refuted as causal differentiators**, consistent with the unchanged
frame-812 stop before/after `06ed749`.

## 2. CR-R4-10 — recount of locally available traces

No BIOS/disc bytes were read into this report; only numeric trace fields and
local source definitions. Two 5DO FIQ traces and three RePlay3DO trace families
exist locally; their provenance must not be mixed.

| Trace | Window | Recount |
|---|---|---|
| `/tmp/r3-artifacts/5do-fiq400.txt` | f=59..399 | 5,338 lines: 3,310 `request`, 2,028 `entry`. Bit counts in `reason1` (requests): bit0 3310, bit3 3310, bit7 1428, bit11 1090, bit2 610, bit29 **461**, bit8 368, bit1 331, bit31 **299** (`reason2` bit0 on 377 lines). |
| `/tmp/5do-fiq.txt` | f=68..2999 | 49,727 lines: 31,112 `request`, 18,615 `entry`; bit29 4,311, bit31 2,759, bit11 21,870, bit7 46,616 lines. Separate longer run (different frame origin). |
| `/tmp/r3-artifacts/5do-clio220.txt` | f=1..219 | 57,241 CLIO reads. `0x40` read at `0x21eb0` 3,431× (f=66..219): bit31 1,280, bit29 877, bit2 835, bit11 455, bit1 153, bit8 122, bit9 125. `0x48` read at `0x21eb4` 3,431×: `0xe0000a06` 2,117, `0xe0000b06` 755 (bit11 enabled from f=109), `0xe0000206` 426, `0xe0000306` 103, `0xc0000202` 30. |
| `/tmp/r3-artifacts/int-850.jsonl`, `clio-int.jsonl` (pre-DMA8 R3) | f=206..849 | 1,474 FIQ events (f=209..849), causes `0x209`×685, `0xb`×641, `0x109`×97, `0xd`×51; `cause` bit29=0 (it omits bit31 by construction). `0x40` at `0x21ea8` read 3,030×: `0x2000000d`×26, `0x20000009`×26 (bit29 52×), bit31 0×; `0x44` INT0_CLEAR `0x20000000` 26×. `0x48` = `0xe0000206`×2,986, `0xe0000306`×128; bit11 never set. |
| `/tmp/r3-artifacts/mmio400.jsonl`, `mmio400.json` (post-DMA8 R3) | f=27..399 (handler reads f=206..399) | 1,190 `0x40` reads at `0x21ea8`: bit31 190 (`0x80000009`×188, `0x80000209`×2), bit29 18 (`0x2000000d`/`0x20000009`×9 each), bit8 75, bit9 199. 188 INT1 dispatches: `0x60` read at `0x21f08`=1, `0x68` at `0x21f0c`=`0x101`, `0x64` clear at `0x21fb0`=1. `0x48`: `0xe0000206`×1,074, `0xe0000306`×103; bit11 never set. |
| `/tmp/r3-artifacts/baseline-1200.json`, `after-dma8-3000.json`, `/tmp/r4-artifacts/run812.json` | f=812 | Both stop at frame 812 (`cpu_swi=158`, `xbus_dmas=12`, `cpu_undefined=0`); pre-DMA8 `cpu_fiq=1372`, post-DMA8 `1368`, `run812.json` `1365`. `dsp_instructions=0`, `dsp_unsupported=0`. |

### Equivalent observation points and timing

The R4 doc's claim that PCs are not comparable ("5DO PCs include `0x0300xxxx`
ROM window; ours are RAM-relative") is also wrong for kernel code: every
corresponding kernel site differs by a **constant +8** in 5DO (DMA completion
`0x2a730` vs ours `0x2a72c` = +4; INT0 handler read `0x21eb0` vs `0x21ea8`;
mask read `0x21eb4` vs `0x21eac`; mask toggle `0x21984`/`0x21990` vs
`0x2197c`/`0x21988`; INT1 handler `0x21f10`/`0x21f14` vs `0x21f08`/`0x21f0c`).
Cycle budgets also match (5DO `208,546` cycles/frame vs ours `208,333`),
which supports this semantic PC mapping. It does not establish that equal frame
numbers or cause bits identify the same FIQ invocation; CR-R4-11 still requires
matching observation timing and corresponding task/interrupt state.

**First observational divergence before/around FIQ (timing):**
5DO's first FIQ request is f=59, first entry f=61, first `0x40@0x21eb0` read
f=66; our first FIQ is f=209, first `0x40@0x21ea8` read f=206/210. The same
kernel FIQ handler becomes active ~143–148 frames later in ours.

**First observational divergence at the equivalent register observation point**
(frames 210–219, `0x40@0x21eb0` vs `0x40@0x21ea8`; our post-DMA8 run):

| 0x40 bit / source | 5DO (287 reads) | Ours post-DMA8 (224 reads) | Ours pre-DMA8 (221 reads) |
|---|---|---|---|
| 11 AudioFIQ (DSP) | 43 (15.0%) | **0** | **0** |
| 31 INT1 summary | 150 (52.3%) | 8 (3.6%) | 0 |
| 29 XBUS DMA | 91 (31.7%) | 4 (1.8%) | 4 (1.8%) |
| 2 CDROM | 86 (30.0%) | 30 (13.4%) | 30 (13.6%) |
| 9 timer3 | 9 (3.1%) | 3 (1.3%) | 3 (1.4%) |
| 8 timer5 | 4 (1.4%) | 71 (31.7%) | 74 (33.5%) |
| 0 VINT0, 3 timer15 | 287 (100%) | 224 (100%) | 221 (100%) |

The cleanest persistent *pre-FIQ* hardware/mask divergence is **INT0 bit 11
(AudioFIQ, `0x800`)**: 5DO's guest mask `0x48` enables bit11 from f=109 onward
(`0xe0000a06`/`0xe0000b06`, 2,872/3,431 handler reads = 83.7%) and 5DO's DSP
raises `GenerateFiq(0x800, 0)` (`Dsp.cs:715`) on 1,090/3,310 requests; our
guest never enables bit11 in `0x48` (`0xe0000206`/`0xe0000306` throughout) and
our `dsp_instructions=0` (the DSP is never stepped by
`crates/replay3do-core/src/machine.rs`, only sampled via `drain_samples`), so
bit11 is never asserted.

By contrast, the handler's INT1 dispatch path itself now matches 5DO PC-for-PC
(+8): both read `0x60`=1, `0x68`=`0x101`, and clear `0x64`=1 (188 times in ours
f=213..399 vs 141 times in 5DO f=74..219). XBUS DMA bit29 is raised and cleared
in both. **Neither INT1/bit31 nor XBUS DMA/bit29 is the first causal divergence.**

### First causal divergence

Still **unproven at instruction level** from locally available traces. The
failure remains bounded to the kernel FIQ handler's dispatch/return decision
during the OpenFolio send (first user spin at `0x284e8`, SWI `0xD13D1014` at
f=812, no kernel wakeup of PrivServer). Bit11/AudioFIQ absence is the strongest
concrete upstream hardware-model divergence found in this window, but no trace
in the local set links AudioFIQ to PrivServer wakeup or to the task switch;
claiming it as the root cause would be speculation.

## 3. Explicit corrections to R4 (`docs/phase2-r4-operator-analysis.md`, `ea09637`)

1. `:55-56` "bit31 set, 461 of 3,310 requests" → bit 29 (XBUS DMA), 461/3,310
   requests; true bit31 count is 299 requests (301 total lines).
2. `:56` "5DO FIQ includes INT1-summary (bit31) requests; ours (pre-DMA8 trace)
   do not" → conflates bit29 with bit31 and pre- with post-DMA8; both bit29 and
   bit31 are present in ours (post-DMA8 for bit31, all runs for bit29).
3. `:13-14` "Address bases differ ... not PC-equal" → kernel code compares at a
   constant +8 PC offset (DMA raise +4); same-PC comparison is valid.
4. `:25` "Guest INT0 mask `0xe0000206` ... excludes bit 3 in both" → bit3 is
   excluded in both, but 5DO's mask predominantly includes **bit11** (AudioFIQ),
   which ours never enables.
5. `:28` "5DO reaches OS shell with bit 3 routinely pending" remains true, but
   it understates the mask/source divergence in bit11 (and bit7/timer7 in 5DO
   `reason1`, 1,428/3,310 requests, never in ours).

## 4. CR-R4-11 — product-code fix decision

**No product-code fix is causally supported; no product or test file was changed.**

* Rejected as uncaused: forcing interrupts, unmasking bit3/bit11, injecting a
  PrivServer wakeup, writing the spin word, changing INT0 bit29/bit31 routing, or
  forcing PC/error values. Bit29 and bit31 already follow the reference
  definitions (`ea09637:crates/replay3do-clio/src/lib.rs:156-158,298-303,626-643`;
  `8eaa1c3:crates/replay3do-core/src/bus.rs:47,511`; the corresponding XBUS
  raise at `ea09637:crates/replay3do-core/src/bus.rs:47,601`).
* Follow-up (requires new evidence, not a code change here): (a) run the
  handler-trace experiment in R4 §Discriminating with INT1/timer/CPSR context
  paired by cause bits at identical handler PCs (`0x21ea8` vs `0x21eb0`);
  (b) determine whether stepping the DSP / AudioFIQ bit11 restores the guest's
  bit11 mask and changes the FIQ dispatch outcome — only then would a DSP clock
  or AudioFIQ change be causally justified; (c) explain the 143–148-frame later
  onset of FIQ and the bit8/bit9 timer-phase difference at the handler read.

## 5. Verification and boundaries

Focused tests on our worktree HEAD `8eaa1c3` (no code changed; these verify the
bit definitions relied on above):

* `cargo test -p replay3do-clio`: **31 passed, 0 failed**, including
  `xbus_dma_completion_uses_int0_bit_29`, `dsp_audio_request_raises_int0_bit_11_once`,
  `raising_the_int0_secondary_summary_bit_is_ignored`, `int1_sources_feed_the_fiq_line`.
* `cargo test -p replay3do-core --lib xbus_dma`: **10 passed, 0 failed**.

License boundaries: reference emulator source (`/tmp/opera11`, `/tmp/5do-src`)
was inspected locally for register/bit definitions only; no code, ROM, BIOS,
disc bytes, or binary blobs were copied or transmitted. Our worktree remains
clean except this documentation file.
