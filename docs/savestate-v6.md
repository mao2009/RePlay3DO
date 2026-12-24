# SaveState v6 contract

> **Addendum (Phase 2 R4): v7 supersedes this file's version.**
> `STATE_VERSION` is now 7. The only payload-semantic change is the MADAM
> DMA8 idle sentinel (`DMA8_LEN = 0xFFFFFFFC`): v6 states whose DMA8
> destination, length and progress registers are all zero (the pre-sentinel
> power-on pattern) are migrated to the idle sentinel on decode; a v6
> state with `DMA8_LEN == 0` but a nonzero destination/progress keeps its
> legitimate zero length. Everything else in this contract is unchanged.

Status: implemented in round 26 (`STATE_VERSION = 6`). v6 adds the CD pacing
phase to the v5 payload; the rest of the contract is the v5 behaviour,
restated here so the next round does not have to re-derive it.

## What changed from v5

`Cdrom::clock` and `Cdrom::next_sector_cycle` were runtime-only
(`serde(skip)`) in v5. In v6 they are serialized, so a restored machine keeps
the sector delivery phase instead of restarting it with the first sector
immediate.

## Saved

| Group | Contents |
|---|---|
| CPU | ARM60 registers, banked registers, CPSR/SPSR, cycles, statistics |
| Memory | 2 MiB DRAM, ROM CRC32, ROM overlay flag, NVRAM |
| MADAM | registers and DMA state (source, destination, remaining length), framebuffer state |
| CLIO | INT0/INT1 pending and mask, timer registers, DSP registers |
| CD device | command/FIFO state, request/accepted/read/completion IDs, media and reset generations, status/poll, pacing `clock` and `next_sector_cycle` |
| Platform | reset request, media paths, media index/selection, eject flag, swap policy, frame count, input buttons/selection |
| Frame | `frame_progress = (start cycle, target cycle, instructions)` for a mid-frame save |

## Not saved

| Item | Reason |
|---|---|
| Debugger/trace buffers, SWI frames, module registry | Diagnostic state; a restored state starts a new trace session (frames are discarded, not silently repaired). |
| CD semantic event log, event limits | Bounded diagnostic ring. |
| DSP `audio_fifo` | Output staging buffer, refilled by the DSP; not architectural state. |
| DSP `audio_fiq` | See below. |

## AudioFIQ

A DSP INT write sets the `audio_fiq` latch and CLIO consumes it in the same
tick. The latch is runtime-only (`serde(skip)`): a decoded state always has no
request pending. `Dsp::validate_state` rejects a live pending latch, but the
save path neither serializes nor validates it; because CLIO consumes it in the
same tick, it is not expected at a frame boundary. A pending latch would be
dropped by save/restore, not restored.

## DMA, interrupts and CD pacing

- An XBUS DMA burst runs in zero emulated time and stops at a pacing
  boundary, leaving the remaining length in the MADAM DMA length register.
  That register is saved, so a restore resumes the transfer.
- INT0/INT1 pending and mask registers are saved; an interrupt edge is not
  re-created on restore, only the level state.
- The pacing invariant checked on load:
  `next_sector_cycle <= clock + SECTOR_CYCLES_2X`. A larger deadline cannot
  be produced by the fetch rule and is rejected as corrupt.

## Compatibility

- v4: explicitly rejected with a `Corrupt` error (the CD layout changed after
  v4 and postcard has no field boundaries).
- v5 and earlier (except v4): rejected with `BadVersion`. No migration is
  attempted: postcard cannot map old bytes onto the new field layout safely.
- A header version that disagrees with the payload's own version field is
  rejected.

## Invalid input

Magic, version, payload size limit, truncation, trailing bytes, payload/header
version mismatch and device invariants (CPU mode/PC, CD FIFO capacities,
packet lengths, media flags, pacing deadline) are all rejected before the
machine is mutated. A failed load leaves the running machine unchanged
(tested).

## Determinism

- Mid-frame save/restore, repeated save/restore and mixed execution APIs are
  tested against an uninterrupted run.
- v6 additionally round-trips the CD pacing phase (unit test
  `pacing_phase_survives_a_state_round_trip`).
- Restoring a v5 state is not claimed to be bit-identical to an uninterrupted
  v6 run; v5 states are rejected rather than approximated.
