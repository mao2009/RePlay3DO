# Real-ROM verification manifest (round 23 B)

Every claim in the round reports points at one of these entries. Copyrighted
BIOSes, ROMs, RAM dumps and traces are never committed; the media digests are
measured locally and deliberately not published.

## Environment

| Field | Value |
|---|---|
| Host | Linux 7.0.0-44-generic, 12 CPUs, 31 GiB RAM |
| Toolchain | rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1 |
| Build profile | debug (tests) unless noted |
| Reference emulator | 5DO 1.27.0 (`FiveDo.Cli`) |

## Entries

### B-23-01: Operamath module entry

| Field | Value |
|---|---|
| Source HEAD | `8e9a2fd` (branch `mao2009/r19-b-debugger`) |
| Executable SHA-256 | `156cc0e4d4dfa9d85c805ffada443e21380df9b7f3fadcef11d328184a3f16cd` |
| libretro core SHA-256 | not built in this round |
| BIOS | oss-3do-bios pinned build, commit `72caebf`, SHA-256 `22a16ce73206568b008cdfdd826147fdd6c6f9f9189d9cfada27b5724b1cd7dc` |
| Media | Psychic Detective Disc 1 (Owner-owned; SHA-256 measured locally, not published) |
| Command | `replay3do trace --bios <oss> --disc <disc1.cue> --frames 700 --filter swi_call,swi_return,swi_unmatched,module_load,module_entry,module_entry_executed --events /tmp/swi.jsonl --json` |
| Trace configuration | instruction and event rings bounded; CD device events enabled |
| Trace SHA-256 | not committed (contains BIOS code and RAM contents) |
| Result | 158 SWI calls, 153 context-unverified pairs, 24 unmatched returns, 0 exact, operamath `entry_executed=true`, 2 entry executions |
| Unverified | module initialization, folio registration, OpenFolio success |

### B-23-02: Operator `0xD13D1014`

| Field | Value |
|---|---|
| Source HEAD | integrated HEAD `9aeaea6` (A+B+C+D validation branch) |
| Executable | debug build of that HEAD |
| BIOS / media | same as B-23-01 |
| Command | `replay3do trace ... --frames 1200 --value 0xD13D1014 --value-register r0 --value-registers-only --dump-addr 0x1f2a00 --dump-len 96 --json` |
| Result | stop at frame 929, PC `0x321d8`, `r0=0xD13D1014`, `[r6+0x58]=0x40000000` |
| Unverified | why the OS starts a second CD operation while its first one is still marked busy |

### B-23-03: CD read sequence

| Field | Value |
|---|---|
| Source HEAD | integrated HEAD `9aeaea6` |
| Command | `replay3do trace ... --frames 950 --filter cd_trace --events /tmp/cd.jsonl` |
| Result | request 107 (LBA 307, 3 sectors) completed at frame 630; no CD event until request 113/114 at frame 930 (LBA 310, 1 sector; LBA 311, 13 sectors), both completed |
| Interpretation | the 300-frame gap is guest-side processing, not a stalled CD transfer |

### B-23-04: 5DO instruction comparison

| Field | Value |
|---|---|
| Source HEAD | `8e9a2fd` |
| Reference | 5DO 1.27.0 `trace --frames 0 --trace-frames 10 --ring 3000000` |
| Command | `replay3do trace-diff <5do.txt> <replay3do.txt> --format instruction --context 4 --window 4096 --ignore-field cpsr` |
| Result | 61,274 records matched by PC; first divergence at BIOS wait code `0x03003664`/`0x03003688` |
| Unverified | whether the reference's VCNT phase or RePlay3DO's is hardware-correct |

### B-23-05: Save-state compatibility

| Field | Value |
|---|---|
| Source HEAD | `8e9a2fd` |
| Old binary | `0e34f34` built in a separate worktree/target |
| Command | old `run --frames 2 --save-state s.state`; old and new `run --load-state s.state --frames 0 --json` |
| Result | v5 loads with identical registers/CPSR/SPSR/cycles; v4 is explicitly rejected |

## Not verified in this round

- Retail Opera BIOS (not available on this host)
- Title screen, input, gameplay, audio, 10-minute run, save/load, disc swap
- libretro serialize/unserialize
- Performance comparison across HEADs
- Independent review
