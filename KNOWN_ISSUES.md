# Known Issues

All items are `KNOWN_ISSUE` unless marked. An issue is a `MERGE_BLOCKER` only
for license violations, copyrighted data, host damage, security, an unbuildable
deliverable or faked results - none are currently open in that class.

## Emulation accuracy

| ID | Severity | Area | Description | Workaround |
|---|---|---|---|---|
| KI-001 | High | DSP | DSP instruction semantics are not implemented. Only NOPs execute; every other instruction is counted in `dsp.stats.unsupported`. Audio from real software is therefore not meaningful. | None. The DAC/FIFO path works for tests. |
| KI-002 | High | CD-ROM | The XBUS CD-ROM implements a command subset and a simplified FIFO protocol. Real game boot from disc is unverified and likely incomplete. | Use ISO/CUE dumps; report commands in logs. |
| KI-003 | High | MADAM | CEL engine only supports unscaled, non-rotated, non-surface-mapped cels. Scaling, rotation, perspective, transparency/overlay modes and CLUT DMA are incomplete. | None. Unsupported CCoBs are counted. |
| KI-004 | Medium | MADAM | VDL display supports 16 bpp direct and 8 bpp CLUT lines only; other bit depths and the full CLUT DMA path are missing. | None. |
| KI-005 | Medium | CLIO | Timer prescaler semantics are approximate; SPORT serial timing is a simple register model. | None. |
| KI-006 | Medium | CPU | No prefetch/data abort generation, no coprocessor support (raises undefined), cycle counts are approximate (1 cycle per instruction plus bus waits). | None. |
| KI-007 | Medium | Media | CHD is not functional (`chd` feature is a stub). | Convert to CUE/BIN or ISO. |
| KI-008 | Low | Media | ZMD support handles the first media entry of the manifest; multi-media selection is not implemented. | Extract the desired disc manually. |
| KI-009 | Low | Media | Multi-file CUE sheets assume the usual contiguous file layout; unusual pregap layouts may be misaddressed. | Use a single-file CUE. |

## Platforms and front ends

| ID | Severity | Area | Description |
|---|---|---|---|
| KI-010 | Medium | GUI | No audio output backend, no gamepad backend and no fullscreen toggle. The GUI cannot be run in this environment (no display). |
| KI-011 | Medium | libretro | Runtime loading in RetroArch was not verified (`libjack.so.0` missing). Disk control callbacks are basic. |
| KI-012 | Medium | Android | `aarch64-linux-android` compiles but cannot link without an Android NDK. No Android runtime verification. |
| KI-013 | Low | Windows/macOS | Build paths exist but no cross toolchain was available; not built or run. |

## Verification gaps

| ID | Severity | Area | Description |
|---|---|---|---|
| KI-014 | High | BIOS | No 3DO BIOS is available in this environment: BIOS boot and video output are `BLOCKED_ENVIRONMENT`. |
| KI-015 | High | Games | No commercial game has been verified to boot (needs BIOS and a more complete CD-ROM/DSP/MADAM path). |
| KI-016 | Medium | Disc swap | The auto/no/manual-reset policies are implemented and unit tested, but the Psychic Detective 1->2->3->1 gameplay path has not been reproduced. |

## Licensing

| ID | Severity | Area | Description |
|---|---|---|---|
| KI-017 | Medium | License | No project license has been chosen; this requires an Owner decision (`LICENSE-NOTES.md`). Not a code defect, but it blocks public redistribution. |
| KI-019 | Low | DSP | Sample timing assumes a 25 MHz system tick while the machine feeds ARM cycles (12.5 MHz), so the DAC cadence is ~22 kHz. Suspected, not proven: the 3DO DSP clock topology is not established here. |
| KI-018 | Low | Analyzers | Only `documentation-analyzer` is installed. The other analyzer-rs tools have no prebuilt binary in this environment and were not run. |

## Reporting

Include the RePlay3DO version, the command line, the disc/BIOS checksums, the
JSON summary (`--json`) and the log lines.
