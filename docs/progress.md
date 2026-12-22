# Development Progress

Updated: 2026-12-22 (round 6 - large-scale CD-ROM implementation)

## Current phase

Round 6: large-scale implementation of the 3DO CD-ROM/XBUS protocol and boot
retry. Candidate on `mao2009/bullhead` (Draft PR #1).

## CD-ROM protocol (round 6)

| Item | Result |
|---|---|
| Protocol identified | 7-byte command packets written to `0x580`; response bytes read from `0x580`; sector data from `0x5C0` |
| Read command | `0x10, minutes, seconds, frames, 0, 0, sector_count` (MSF with 2-second lead-in) |
| Evidence | every read packet was matched against the real disc image; reconstructed sectors uniquely identified the LBA (e.g. `[10,00,02,46,00,00,01]` -> LBA 70, `[10,00,05,02,00,00,01]` -> LBA 227) |
| Init commands | `0x82`, `0x8B`, `0x8C`, `0x8D` with observed response streams ending in `0xE3` |
| Implemented in RePlay3DO | packet assembly, command decode, response FIFO, MSF decode, data FIFO fetch from media |
| Boot with the ROM | read packets are issued (352 commands by frame 600) |
| Sector data transferred | 0 - the Boot ROM waits in a poll loop before reading the data FIFO |
| OS load | not reached |

The earlier assumption that the drive uses standard SCSI CDBs was wrong for
this interface; `0x06`/`0x83` are 3DO packet commands, not SCSI opcodes.

## Other work

* Reference MMIO traces with PCs were compared; the XBUS register direction
  was corrected in round 5 and the packet write path now pushes one byte per
  32-bit store (matching the reference's `uint8_t` cast).
* Media: ZMD multi-media selection, CHD backend (round 2) unchanged.

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS (79 tests) |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |
| Analysers | see final report |

## Remaining blockers

1. The Boot ROM's poll loop after a read packet never terminates in RePlay3DO;
   the drive handshake bits it waits for are not modelled yet.
2. No OS control transfer, no game boot.
3. Owner decisions: MIT adoption, merge/tag/release, advisories.

## Elapsed time

See the final report.
