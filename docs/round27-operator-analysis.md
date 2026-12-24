# Round 27: Operator stop analysis and CR26 dispositions

Branch: `mao2009/r27-operator`, based on the round-26 integration HEAD
`5ca5116`.

## 1. Reproduction

Same BIOS (the locally built oss-3do-bios image, not committed) and disc
(Psychic Detective USA Disc 1). RePlay3DO still prints:

```
Filesystem startup completed.
oper: couldn't open 'Operamath' folio, err -784527340   (0xD13D1014)
```

5DO 1.27.0 with the same BIOS and disc reaches the OS shell
(`Press STOP to quit.`) by frame 220, also with `--cd-speed 1x` and `2x`.

## 2. What was ruled out

| Hypothesis | Experiment | Result |
|---|---|---|
| CD pacing is the blocker | Rebuilt with `SECTOR_CYCLES_2X = 0` | Same failure at 900 frames; **rejected** |
| XBUS DMA underrun loses module data | Exposed `xbus_dma_underruns` in the CLI JSON | **0** in 1000 frames |
| Operamath module is truncated | Compared RAM with the three disc sectors (LBA 306-308, MODE1/2352 payload) | The full image **is** at `0x40f00` (all 0x1800 bytes match) |
| First PC divergence (VCNT poll) is the cause | VCNT is a free-running counter and the two runs reach the loop at different cycle counts | Not established as causal; no claim |

Note on endianness: 5DO's RAM dump stores each ARM word little-endian,
RePlay3DO's dump stores it big-endian. Comparisons reverse each 4-byte group
of the 5DO dump.

## 3. New finding: the module registry reports a staging copy

At frame 240 the operamath image exists twice in RePlay3DO:

| Address | Content |
|---|---|
| `0x40f00` | The real 3-sector module; matches the disc for all `0x1800` bytes |
| `0x36500` | A staging copy: only the first sector, `0x800` bytes |

The debugger's AIF scanner registers the staging copy (`source: aif_dma`).
Its `module_entry` / `module_entry_executed` events at `0x38230`
(`0x36500 + 0x1d30`) therefore describe the staging copy, **not** the loaded
module at `0x40f00` (entry `0x42c30`). The real Operamath entry is never
entered. This does not change emulation. The interpretation is inferred from the
RAM contents and address arithmetic and is not yet confirmed by an OS-level
instrumentation trace.

## 4. Failure dispatch (unchanged)

`0x32824: blne 0x32384` is taken in RePlay3DO. `0x32384` reads
`[r0+0x10e]`; the type byte is 0, and the default arm stores the literal
`0xD13D1014` (`0x32250`) at `0x32440`.

A 5DO stop at the same PC reached it in a **different invocation** (different
stack contents), with `r1 = 0xE3` and the branch not taken. Because the
invocations differ, this is not a proven semantic divergence and no fix is
based on it. The r1 value in RePlay3DO comes from a message-port field read at
`0x328ec`; the object and its owner are still unidentified.

## 5. CR26 dispositions

| ID | Disposition | Evidence / action |
|---|---|---|
| CR26-01 | FIXED | PR #16 body and this record are updated to the final counts/state |
| CR26-02 | DEFERRED_WITH_REASON | The AudioFIQ latch is consumed by CLIO in the same tick and is `serde(skip)`; it is documented as runtime-only, not claimed as saved. A save-path validation would need an API change |
| CR26-03 | CONFIRMED (mitigated) | Input is bounded by `MAX_STATE_BYTES`, postcard reads only from the slice, crafted-length tests exist. Memory/time limits beyond that are not claimed; fuzzing not run |
| CR26-04 | FIXED (file path) | `write_state` calls `SaveState::validate()` before writing; new test `write_state_refuses_a_state_it_could_not_load`. In-memory `SaveState::encode`/`Machine::state_bytes` (used by libretro `retro_serialize`) still do not validate before encoding |
| CR26-05 | FIXED | v4 message no longer implies a migration that does not exist |
| CR26-06 | CONFIRMED / unverified | CI now emits a warning and a `BLOCKED_ENVIRONMENT` summary instead of a silent `exit 0`; the Android build is still not verified without an NDK |
| CR26-07 | FIXED | `scripts/check-libretro-abi.sh` checks an explicit 25-symbol list; CI uses it instead of a symbol count. All 25 are exported |
| CR26-08 | DEFERRED_WITH_REASON | License state unchanged: `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; `cargo deny` licenses still fail on first-party crates |
| CR26-09 | FIXED (v6) | Pacing deadline validation rejects a deadline more than one sector period ahead; saturating arithmetic |
| CR26-10 | FIXED (partial) | Machine-level test `cd_read_pacing_survives_save_and_restore` compares delivered bytes and RAM across a mid-READ save/restore. Full interrupt/DMA in-flight comparison is still open |
| CR26-11 | OPEN | First-sector immediacy is documented as not independently measured; no delay constant was added |
| CR26-12 | OPEN | Operator stop narrowed, not fixed |

## 6. Remaining work

1. Identify the message-port object at `0x1fd5f0` and why its field makes
   `r1` bit 4 set.
2. Compare the *same* invocation between 5DO and RePlay3DO (stack signature
   or gdb), not the same PC.
3. Decide whether the staging-copy module registration should be labelled
   unverified.
4. CR26-11 first-sector timing against the reference.
5. Full CD/DMA in-flight restore comparison.
