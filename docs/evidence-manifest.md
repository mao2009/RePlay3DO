# Round 20 A evidence manifest

This manifest makes the round-20 A boot investigation reproducible. It records
only paths and hashes: no BIOS, game data, NVRAM or RAM dump is added to the
repository (see `docs/verification.md` and the project rules on copyrighted
data). The artifacts themselves are local debugging data and must not be
published.

## Inputs (read-only)

| Input | Identity |
|---|---|
| RePlay3DO source | `mao2009/r20-a-privserver`, started from `2057d27` (round 19 B), common base `5ad981a` |
| 5DO | 1.27.0, `/home/loach/opt/5do/FiveDo.Cli` |
| Opera core | `opera-libretro` `ad9d717`, `/home/loach/src/opera-libretro/opera_libretro.so` |
| BIOS | `oss-3do-bios` `72caebf`, independently rebuilt, 1 MiB, sha256 `22a16ce73206568b008cdfdd826147fdd6c6f9f9189d9cfada27b5724b1cd7dc` |
| Disc | Psychic Detective (USA) Disc 1, `/home/loach/rom/3do/Psychic Detective/` |
| Disc cue | sha256 `f54f1a0c07ad76bb5122c4eb4440b9d11f49512c532511c6229fa7552c35278c` |
| Disc bin | sha256 `43d2c2005a83cbdc3b4c9049755875043e698f9c6e962ffe1bcaee03ede72d83` |
| Emulator source | commit `fe4768c` on `mao2009/r20-a-privserver` (the boot results were measured at `704ae5d`; `fe4768c` only resets pending SWI frames at trace start, which does not change guest execution) |
| Emulator binary | release build from `fe4768c`, sha256 `81248a9cea7c1a87bfdd8a9209e1b35ce7430d731c3029fbca6479d080c9c58c` |

The BIOS was rebuilt from a separate clone so that no other session's worktree
is used for results.

The artifact hashes in this document were produced by the binary built from
`704ae5d`. The later commits `fe4768c` (debugger bookkeeping only: pending SWI
frames are dropped at trace start) and `908b373` (this document and labels)
do not change guest execution, so they do not invalidate the artifacts.

## Commands

Baseline and full event trace (3000 frames):

```sh
replay3do trace \
  --bios oss-3do-bios.bin --disc "Psychic Detective (USA) (Disc 1).cue" \
  --frames 3000 --no-audio \
  --events events-3000.jsonl --event-limit 1000000 \
  --filter swi_call,swi_return,exception,exception_return,mode_change,module_load,module_entry,fiq,irq,timer,dma,cd_command \
  --json > trace-3000.json
```

SWI pairing after the product fix (1600 frames):

```sh
replay3do trace ... --frames 1600 --filter swi_call,swi_return \
  --events swi-fixed.jsonl --event-limit 200000
```

Breakpoint at the Operator error print (confirms the failing name and value):

```sh
replay3do debug ... --frames 3000 --break-pc 0x28b00 --banked \
  --dump-addr 0x200600 --dump-len 64
```

Watch the error value in the task area:

```sh
replay3do trace ... --frames 1200 --filter watchpoint,swi_call,swi_return \
  --watch 0x1f0000-0x1fffff:w=0xD13D1014 --events watch-err.jsonl
```

## Artifacts

Local directory `/home/loach/r20-artifacts/` (not committed):

| File | sha256 |
|---|---|
| `trace-3000.json` | `84a64f2c8a21200646f5cfd0ff38800829ae03b7a5f8d017830f742400869faf` |
| `events-3000.jsonl` | `5d5f28f5defab9c04957675b9f3fc47acf2e2d721929a1808d956198edcec572` |
| `watch-opm.json` | `ae056efbeeae7879b4b45f154c330e7f63a84a90e90a76b09732abf3441b631d` |
| `watch-gfx.json` | `12b6c171c3ce9e28a8b5f2fa54f39e43c212126270d6c471d39f33b2edc27d7c` |
| `watch-aud.json` | `b48cfdbad5cea168008ebcc856aaeaebb16f604bdeecf1fa15d44e31910e2e67` |
| `watch-40f00.json` | `6ea59bf5f88953f2d1e61af4d8a5ab656913a6bd58e64de0da0b28f1fd243225` |
| `swi-fixed.jsonl` | `84e5e0424a0e1aa00ce25cd979f3326e11e13c96d9a41bda592e7c0fc37081a2` |
| `ram-340.bin` | `c11e88e36d0ee0ef94d7a3e552cd9254f0f738e318112a1e3786515fee74980d` |
| `ram-600.bin` | `a5c5859c7876e16caa4f892881de8c3aabbdbbcd97361beb0cae64f10cb8ed4b` |

5DO reference logs from the same BIOS/disc combination are under
`/home/loach/r19-artifacts/5do/`.

## Reproducing the conclusions

1. Build the pinned BIOS and check the sha256 above.
2. Run the 3000-frame event trace; `trace-3000.json` lists the loaded modules
   (`operamath` at `0x36500`, frame 337; `graphics` at `0x364e0`, frame 930;
   `shell` at `0x364d0`, frame 2130).
3. Run the fixed SWI trace; the SWI at `0x34580` at frame 332 returns
   `0xD13D1014` at frame 929.
4. Break at `0x28b00`; `r1 = 0x28b9c` ("Operamath"), `r2 = 0xD13D1014`.
5. Watch `0x1f0000-0x1fffff` for the value; the first write is at PC `0x32440`
   to `0x1f2a5c` at frame 629.

## Limits

* Frame numbers are RePlay3DO frames; 5DO reaches the same OS points earlier
  because of a different CPU timing model.
* 5DO's private-folio banners are not produced by guest module code, so no
  milestone is claimed from a 5DO comparison.
* The official meaning of `0xD13D1014` is not established by this evidence.

## Round 21 A integration evidence

Regenerated at the integration head; the round 20 A artifact hashes above are
not reused as round 21 results. The measurement commit is `640552a`. The
review-fix commits after it change documentation and debugger bookkeeping
only (SWI frame discard on session start and on save-state restore). Guest
execution is unchanged by them, but the artifacts below were recorded at
`640552a` and were **not re-recorded**; a trace-level hash may differ because
the SWI discard bookkeeping changed.

| Input | Identity |
|---|---|
| Measurement commit | `640552aedee0e09a4fde78c0f2611d716201e2cc` on `mao2009/r21-a-integrated-boot` (final reviewed HEAD: `4d38def`; later commits are docs and debugger bookkeeping) |
| Lanes merged | B `02b779f`, A `276f0fe`, C `9e5a573`, D `c7125c3` (all based on `5ad981a`) |
| Emulator binary | release `replay3do`, sha256 `7f8c7742f20b5a3825157214435fbbf37528e38de0cdbef47ddd5dc5acc654d9` |
| BIOS | `oss-3do-bios` `72caebf`, sha256 `22a16ce73206568b008cdfdd826147fdd6c6f9f9189d9cfada27b5724b1cd7dc` |
| Disc | Psychic Detective (USA) Disc 1 (cue/bin hashes in the round 20 A table) |
| Tests | `cargo test --workspace`: 493 passed, 0 failed |
| Quality gates | `cargo fmt --all --check`, `cargo check --workspace --all-targets`, `cargo clippy --workspace --all-targets` (no errors) |

Trace runs (3000 frames unless noted, `--no-audio`, pinned BIOS and Disc 1):

| Artifact | Command focus | sha256 |
|---|---|---|
| `r21-mmio-clio.jsonl` | all CLIO MMIO, 1000 frames | `72af0e6604f05248d9f9a393546ce00a8b9afbf9d2fceee011e242c1d31e3e5c` |
| `r21-cdtrace.jsonl` | FIQ + CD command, 1000 frames | `1d9cff2bfec84062986110bb785498d66246181ce0c10ecd7d9dfbe91024ee25` |
| `r21-watch-58b.jsonl` | watch `0x1f2a58` = `0x40000000` | `89dfd57da34f880506a41f9e0f2f5d8a0c8a50e40c7fd19bd9b2fa8178ef41af` |
| `r21-swi.jsonl` | SWI call/return/discard | `77db6646ff22a66f078b0a94ca62f80059e7ec2b98846fc4f6e2f7f405713419` |

Observed at this head: the busy bit at `0x1f2a58` is set by the OS at PC `0x32258`
(frame 629); the CD FIQ (`cause` bit 2) is delivered at frames 629-630 and again
at 930; no CD interrupt is delivered in between. This is evidence, not a proven
root cause.
