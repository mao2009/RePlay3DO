# Third-Party Notices

RePlay3DO `v0.1.0-alpha.1`.

## Rust dependencies

These crates are used as libraries. Their licenses are recorded from their
published package metadata.

| Crate | Version | License |
|---|---|---|
| base64 | 0.22.1 | MIT OR Apache-2.0 |
| bincode | 1.3.3 | MIT |
| clap | 4.6.10 | MIT OR Apache-2.0 |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 |
| font8x8 | 0.3.1 | MIT |
| minifb | 0.29.1 | MIT OR Apache-2.0 |
| serde | 1.0.230 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | MIT OR Apache-2.0 |
| tempfile | 3.27.0 (tests) | MIT OR Apache-2.0 |
| thiserror | 2.0.21 | MIT OR Apache-2.0 |
| zmd-core | 0.1.0 | MIT |

Optional, not enabled in this build:

| Crate | Version | License |
|---|---|---|
| chd-rs | 0.1.1 | verify before enabling the `chd` feature |

Transitive dependencies are listed in `Cargo.lock`; each keeps its own license.
No third-party source code was vendored or modified.

## Emulator sources consulted as specifications

RePlay3DO was written independently in Rust. The following projects were
studied for hardware behaviour (register maps, memory map, boot sequence,
disc-swap evidence). **No code was copied or translated from them.**

* **Opera / opera-libretro** - https://github.com/libretro/opera-libretro and
  the Owner's fork https://github.com/mao2009/opera-libretro
  Opera is derived from FreeDO. Its license (see the project's `LICENSE`)
  requires full credit for non-commercial use of knowledge obtained by
  studying its sources, and forbids commercial use without owner approval.
  We credit Opera, FreeDO and their authors here:
  Alexander Troosh, Maxim Grishin, Allen Wright, John Sammons, Felix Lazarev.
* **FreeDO** - the original 3DO emulator by the authors above.
* **4DO** - https://github.com/4do/4do
* **5DO** - https://github.com/purelogiccode/5DO (Binary/5DO, used as a
  comparison reference only).

Any redistribution or commercial use of RePlay3DO must re-check the obligations
above. This is one reason the project license is still pending.

## Data not included

No 3DO BIOS, font ROM, game disc image, NVRAM image or save state is included
in this repository or in the build artifacts. All such data must be supplied by
the user.
