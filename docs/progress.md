# Development Progress

Updated: 2026-12-23 (round 23 B integration)

## Current phase

The in-disc 3DO OS boots through FileSystem startup, but the Operator cannot
start the private folios (Operamath/graphics/audio) or the shell. The round-20
work is on `mao2009/r20-a-privserver`, stacked on the round-19 B analysis
platform (`2057d27`).

## Round 20 A results (PrivServer / game boot, PARTIAL / CHECKPOINT)

Round 20 A starts from `2057d27` (round 19 B integrated; common base
`5ad981a`) on `mao2009/r20-a-privserver`. Baseline with the analysis platform:
437 tests pass. The pinned BIOS is `oss-3do-bios` `72caebf`
(sha256 `22a16ce7...`) with Psychic Detective Disc 1.

| Item | Result |
|---|---|
| Analyzer fix (product) | `swi_return` was paired by order with the next supervisor exception return, which is wrong whenever the kernel switches tasks inside a SWI: observed returns were reported at non-return PCs (`0x34488`, `0x33e28`). The pending frame now carries the SWI return address and a return is emitted only for the matching PC. Regression tests: `swi_return_is_not_paired_across_a_task_switch` and `a_new_trace_session_drops_pending_swi_frames`. 439 tests pass. |
| R19A-01 (5DO evaluation) | Corrected: 5DO never executes the module code at `0x40F00`/`0x40F40`/`0x4a96c`/`0x41000`, so its module banners are not produced there (HLE is likely, not proven). 5DO is still usable for CD/XBUS and instruction-level comparisons, but not for private-folio startup. |
| R19A-02 (PrivServer port) | **Unverified.** The cached value at `0x26bb4` is `0x1b`, but the item table, object type, port name, owner task and queue state were not decoded, so it is not claimed to be a valid port. |
| R19A-03 (terminology) | `FIRST_OBSERVED_FAILURE` = `OpenFolio("Operamath")` returning `0xD13D1014`. `FIRST_BEHAVIORAL_DIVERGENCE` is not claimed: there is no reliable reference for real OS module startup. |
| R19A-04 (module execution) | PRIVFOLIO AIF headers are parsed by the tracer (operamath entry offset `0x1D30`, graphics `0x6BBC`, audio `0x9A6C`). Operamath is DMA-loaded at `0x36500` at frame 337, graphics at `0x364e0` at 930 and shell at `0x364d0` at 2130. The `0x40000+` area is reused (frame 600: a branch table at `0x40F00`; frame 3000: the audio AIF header), so the round-19 statement that no module code runs is superseded: module code does run in the `0x3xxxx` staging area. Whether the relocated entry runs is still unproven. |
| R19A-05 (error path) | `OpenFolio` (SWI `0x10024`, caller `0x34580`) is called at frame 332 and returns `0xD13D1014` at frame 929 (597 frames). At `0x25abc` the send result is `0xD13D1014` in `r7`; the first send returned `0xD556F101` (the retry sentinel in `r12`), then the NonPrivServer retry returned `0xD13D1014`. The value is written to `0x1F2A5C` by `STR r2,[r1,#0x5c]!` at PC `0x32440` (frame 629), from the literal at `0x32250` loaded in the state switch at `0x32384`. The official meaning of `0xD13D1014` is **not confirmed**. |
| Timing test | Rebuilding with `ROM_FETCH_CYCLES` 4 instead of the provisional 17 reproduced the same folio failures (147 sectors read), so this failure is not a timing race in that parameter. The constant was restored to 17. |
| IRQ 0 | Not treated as a defect: the reference (Opera) also has no separate CLIO IRQ output; INT1 is summarised into FIQ. |
| Milestones | Reached: M01-M05 (BIOS boot, CD access, OS loaded, OS handoff, filesystem ready). Not reached: M06 PRIVSERVER_READY and later. |
| R19A-06 (evidence) | See `docs/evidence-manifest.md` (source commit, BIOS/disc/binary hashes, commands, artifact hashes, reproduction). No BIOS, ROM or RAM dump is added to the repository. |
| R19A-07/08 (documentation) | `Current phase` is updated and the old KI-035 statements are explicitly superseded in `KNOWN_ISSUES.md`; the historical round text is kept for the record. |

## Round 20 results (multi-track TOC, boot investigation)

Round 20 starts from `9e5a573` on `mao2009/r20-supervisor`.

| Item | Result |
|---|---|
| `0x8C` READ_TOC | Request byte 2 is a track selector (`0xAA` = lead-out). Implemented track selection, the lead-out entry (last track control) and the two-byte tagged error for invalid tracks. 5DO with a synthetic two-track CUE answered track 2 with `8C 00 10 02 00 47 0C 34 00 E3`. |
| Multi-track tests | Synthetic multi-file CUE (data + 2 audio tracks) covers first/last track, per-track CDCTL, nonzero start LBA, lead-out and `0xAA`; a disc-change test covers geometry replacement. |
| MSF boundaries | Tests for the 99:59:74 saturation, its inverse and the error range. |
| 5DO ~300-sector difference | Explained: 5DO reports the ISO volume size (320000 sectors) in `0x8B`; the reference `disc_data` reports the TOC lead-out (320302). No value was subtracted. |
| READ count | The reference reads a 24-bit count; adopting it regressed the Boot ROM label read because the data path is unpaced. Reverted and recorded as open work. |
| CLIO `0x308` | Read mirror of `0x304` implemented and tested. |
| Operator folio | Still failing (`0xD13D1014`). Module registry empty, module header never read by the kernel. Root cause open; ARM exception paths reviewed with no defect found. |
| Agents | 2 parallel investigations (max 2); 1 launch failure (deprecated model), 1 completed; 1 delegate completed. |
| Tests | `cargo test --workspace`: 393 passed, 0 failed. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.11. |

## Round 19 C results (provenance reimplementation)

Round 19 C starts from `5ad981a` on `mao2009/r19-c-provenance`. This is the
first round since round 15 to replace product code for a provenance item.

| Item | Result |
|---|---|
| CD `0x8B` disc info | The fixed `[0,1,1,0x47,0x0C,0x34]` payload is replaced by values from the inserted disc's TOC: first/last track and lead-out in absolute MSF (`lba_to_msf`, LBA + 150). The old MSF was exactly Psychic Detective Disc 1's lead-out, not a drive constant. |
| CD `0x8C` TOC | The fixed track-1 entry is replaced by the first TOC entry from the media: `CDCTL` (0x14 data / 0x10 audio), track number and start MSF. |
| Evidence | The reference core's runtime save states (`~/opera-verify/**/*.state`) store `disc_data`: Disc 1 `71:12:52` (lead-out 320302), Disc 2 `68:22:02`, Disc 3 `70:38:42`; `msf_current` is always `current_sector + 150`, and the track-1 TOC entry is `[0,0x14,1,0,0,2,0,0]`. |
| Independence limit | Same agent did the investigation and implementation; the evidence is reference runtime data, not hardware documentation. Not a certified clean-room implementation. |
| Tests | `cargo test --workspace`: 388 passed, 0 failed (4 new tests). Save-state format is unchanged (no new state fields). |
| Not done | No disc image is available on this host in this session, so real-ROM boot regression was not measured. `0x8D`, `0x83`, `0x82`, the READ_ID persona, the DSP encodings, the ROM wait figure and the MADAM table remain unresolved. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.10. |

## Round 19 results

Round 19 starts from `5ad981a` on `mao2009/r19-d-quality` (independent
worktree `r19-d`). Items D-1..D-9 were discovered in round 17 and were still
open in round 18.

| Item | Result |
|---|---|
| R17-CR01 approval reuse (HIGH) | **FIXED.** Baseline schema v2 records the stable fingerprint, id, severity, disposition, subject, message, detected, location, package name/version/origin, license expression and evidence. Duplicate keys are rejected. An approval clears a blocker only when the key *and* every recorded field match; a changed finding is a new finding. Approvals from legacy schema/1 entries are never carried over (identity cannot be proven). Covered by `scripts/test_license_gate.py`. |
| R17-CR02 contract check (HIGH) | **FIXED.** `check` runs whenever `license.contract.toml` exists and its report is validated like the others. A missing contract is reported as "check not run" and fails gate mode; it is never a compliance pass. This repository has no contract (Owner decision LA-01), so the contract check is currently NOT RUN and the gate fails for that reason in addition to the unapproved blockers. |
| R17-CR03 tool pinning (MEDIUM) | **FIXED.** Gate mode requires the expected full commit, binary SHA-256, build profile and HEAD; a dirty analyzer build is rejected. The report's embedded tool build stamp must equal the binary's `--version`, and `schema_version`/`tool_version` are pinned. |
| R17-CR04 JSON structure (MEDIUM) | **FIXED.** Strict validation of top-level fields, types, enums, `status`, `analysis_scope`, `evidence`, `summary` (including `by_id`) and diagnostics. An unknown severity or disposition is a hard format error (exit 2), never a non-blocking finding. |
| R17-CR05 report mix-up (MEDIUM) | **FIXED.** Report `analysis` identity is validated per command kind (`scan`/`dependencies`/`check`), and all reports must agree on repository, source HEAD, source prefix, configuration digest and tool build. Two reports cannot share an execution session. A dependencies report passed as scan is rejected. |
| R17-CR06 media_selection (MEDIUM) | **FIXED (and the simple `media_paths.len()` validation is REFUTED).** `media_selection` indexes media objects *inside the selected disc image* (ZMD archives can contain several), not entries of `media_paths`; it belongs to `media_index`, is reset on a disc change and survives an eject. Validation now requires `media_index` when the selection is non-zero and never compares it with the playlist length. Ejected, multi-disc and one-path-many-media states decode; an invalid selection fails at restore against the backend and leaves the machine untouched. Tests in `savestate.rs` and `machine.rs`. |
| R17-CR07 baseline diff (MEDIUM) | **FIXED.** `--mode diff` reports added, resolved and changed findings (same id/subject, different fingerprint) and explicitly warns that an approval is not carried over. It shares the R17-CR01 record format. |
| LA17-CR01 build provenance (HIGH) | **FIXED** in license-analyzer-rs. `build.rs` declares HEAD, index, `logs/HEAD`, packed refs and the branch file as rebuild inputs, and uses git only when the enclosing repository is this project. `scripts/verify-build-provenance.sh` passes for consecutive builds after a commit, dirty/untracked, detached HEAD, packed refs, linked worktree, no-git source and a copy vendored in a foreign repository. |
| LA17-CR02 carrier over-exclusion (MEDIUM) | **FIXED** in license-analyzer-rs. Carriers are text documents: programs are excluded (`license-analyze.sh`, `license_check.py`, `LICENSE.rs`), structured license documents are parsed (JSON/YAML/TOML/SPDX tag-value), and an explicit manifest `license-file` is honored. Both false positives and misses are tested. |
| Issue #4 re-verification | **FIXED.** `load_ledger` keeps `NotFound`, `Escape`, `PermissionDenied` and other I/O errors distinct, with regression tests for a missing ledger, traversal, an unreadable file and a directory. |
| license-analyzer-rs pin | `06ed44747c86e5c891f710d885c72eee39271d54` (Draft PR #6), release profile, binary SHA-256 `55284656008b03a5556ef0e5fd93867f0b826eab0c5e59b2f08a527c3162731a`. |
| Fuzzing | `savestate_decode`: 220,549,487 runs in 901 s, no crash, peak RSS 587 MB. Coverage is low (29 edges) because the decoder rejects almost every input at the magic/version header; corpus and dictionary seeding is a follow-up. No new target was added for media/CD/CUE/ZMD/MCP in this round. MCP path-confinement TOCTOU is documented as residual risk with mitigations (`MCP.md`), not claimed fixed. |
| Quality gates | fmt, build, release build, clippy and all workspace tests pass (clippy keeps pre-existing warnings in other crates; CI does not use `-D warnings`). `cargo deny check licenses` still fails on the same unlicensed first-party crates (Owner decision), matching LIC024; it is not exempted. The license gate fails on 7 unapproved LIC024 blockers plus the missing contract. |

## Round 17 results

Round 17 starts from `883f64b` (PR #4, `mao2009/bullhead-r16`) on
`mao2009/bullhead-r17`. Baseline: 381 tests pass.

| Item | Result |
|---|---|
| Operator folio failure | **Not resolved.** `0xD13D1014` is a compile-time constant of the OS error family `0xD13D10xx` (found in the Operator/FileSystem code, not garbage). The operamath module is loaded correctly from disc LBA 306-308 at RAM `0x040F00` (bytes match the image), the private folio node is byte-identical to 5DO's, and a `$tasks/shell` task object exists. The module entry still never runs, so `OpenFolio("Operamath")` fails and the shell task is not found. Next blocker: why the loaded modules are not started. |
| XBUS interrupt (R16-CR02) | The interrupt request is device-level again, not gated by the MMIO window: `take_interrupt` sees drive and controller conditions while another slot is selected. `poll_value` stays windowed. Tested. |
| XBUS status API (R16-CR03) | `has_status` is documented and tested as the selected-window view; `has_data` as physical device state used by DMA; peeks are side-effect free. |
| Poll reset (R16-CR04) | A `POLL_RESET` write clears every condition bit (not only ERROR), the FIFOs, a half packet, pending sectors, the interrupt latch and controller state; the resulting state passes `validate_state`. Tested. |
| Media selection (R16-CR01) | `media_index` must address a saved path (this also rejects an index with no paths); an ejected tray with index and selection stays valid because it is reopened then ejected on restore. Tested. |
| Save durability (R16-CR08) | The rename is the commit point. A directory-sync failure after it returns the new `DurabilityUnknown` error instead of pretending the old state is intact; no equivalent on Windows, documented. |
| XBUS comments (R16-CR09) | Open-bus behaviour documented where the old text said reads return zero. |
| license-analyzer-rs | Issue #4 fixed (missing ledger is `NotFound`, not `Escape`), LIC010 false positive fixed (program extensions are not license carriers), build provenance (`--version`) added. Draft PR #6 at `403e9e0`. |
| License quality gate (R16-CR05..07) | `scripts/license_gate.py` validates the JSON (schema, tool version, status, summary consistency) and implements report/gate/baseline/diff. Baseline recorded, gate correctly fails on the 7 unapproved first-party blockers, diff is 0 added / 0 resolved. No exemption is approved. |
| Fuzzing | `cargo +nightly fuzz` target `savestate_decode` added. See the final report for the measured runs; no crash was found. |
| Tests | `cargo test --workspace`: 384 passed, 0 failed. |

## Round 16 results

Round 16 starts from the merged `mao2009/bullhead-r15` (`3788d68`) and
`mao2009/bullhead` (`1a067af`) on `mao2009/bullhead-r16`. Baseline after the
merge: 368 tests pass.

| Item | Result |
|---|---|
| Save-state security (R-01..R-04) | Header/payload version mismatch rejected; states written through an exclusive random temp file in the destination directory then fsynced and renamed (symlink replaced, not followed; failures keep the old state and remove the temp file); reads go through one handle with a hard 64 MiB `take` limit; every device validates its decoded invariants (ARM pc/mode, MADAM sizes/VDL/width, CLIO counters, DSP phase/pc, CD-ROM FIFO/packet/pending-sector bounds, media index, input selection, swap policy) and a mutation test feeds crafted payloads to the decoder. |
| CD-ROM (R-05..R-07) | Controller responses now assert the interrupt line like the poll register; the controller reply queue is bounded; disc change clears drive state but preserves bus-level controller state (documented and tested); `0xE1` documented as the observed controller persona (`0xE3` minus double speed), not "READY only". |
| XBUS per-device windows | The drive FIFOs/conditions are visible only through device 0, the controller through `0x0F`; other slots read an open bus (conditions high, status/data `0xFF`) and their writes are discarded. This removed a 15x response replay loop. |
| Command framing | `ABORT (0x08)` executes on its opcode byte alone, and `ABORT`/`FLUSH` answer with the 31-byte padded status. Previously a one-byte ABORT swallowed the next six command bytes and desynchronised the stream. |
| Boot milestones | With oss-3do-bios (pinned build of `72caebf`, sha256 `22a16ce7...`) and Psychic Detective Disc 1: BIOS_RUNNING, CD_ACCESS_REACHED, OS_LOADED, OS_KERNEL_RUNNING, XBUS_PROBE_COMPLETED, CD_DRIVER_INITIALIZED, DMA_TRANSFER_VERIFIED, FILESYSTEM_READY. 147 sectors read, 86 XBUS DMA transfers. The next blocker is Operator folio startup: `couldn't open 'Operamath' folio, err -784527340` and `no shell task`. LaunchMe is not loaded and no game code runs. |
| DMA evidence | A DMA target buffer was matched byte-for-byte against the disc image (LBA 306 user data at RAM `0x36500`), so the transfers move real sector data, not just a counter. |
| 5DO reference | 5DO 1.27.0 with the same oss BIOS and disc reaches the game: single READ_ID, mode set, then continuous READs. Its command trace was used as the reference for the XBUS and framing fixes. |
| license-analyzer-rs | v0.1.0 (`df9dc1b`) integrated as a development tool (see `docs/license-audit.md` 16.8). 7 MERGE_BLOCKER findings, all LIC024 on first-party crates without a license field (Owner decision); no third-party license finding. |
| Tests | `cargo test --workspace`: 381 passed, 0 failed (368 baseline + 13 new). |

Environment limits: no original 3DO BIOS is available on this host, so the
pure-BIOS configurations (A/C) could not be run; the comparison uses
oss-3do-bios with RePlay3DO (D) and with 5DO (B). The oss-3do-bios worktree is
shared with another session and is being rebuilt concurrently, so its build is
pinned by commit and sha256 for these results (a later uncommitted build read
only 8 CD commands).

## Round 15 results (in progress)

Round 15 runs from `c4c1e2b` on `mao2009/bullhead-r15` (Draft PR #1 target).

| Item | Result |
|---|---|
| ZMD | `zmd-core` 0.1.0 -> 0.2.0; `zip` 2.6.1 -> 9.7.3; RUSTSEC-2026-0548 no longer in the tree. The MODE1/2048 cooked-sector offset test still passes and a new two-media archive test covers disc selection. |
| Save states | `bincode` 1.3.3 -> `postcard` 1.2.0 (RUSTSEC-2025-0141 cleared), `STATE_VERSION` 4, bounded decode with truncation/trailing/oversized/crafted-length tests. |
| Advisories | `cargo deny check`: advisories ok, bans ok, sources ok. `licenses` still fails only for the eleven first-party crates without a `license` field (Owner decision). |
| DSP provenance | Shifter selector, CLIP direction, feedback composition and ALU decode re-derived; shift amounts, CLIP guard, feedback layout and ALU code map remain interoperability data. |
| CLIO provenance | CSTAT write handler restated field by field with a table-driven test; behaviour checked for all 65,536 old/written byte pairs. |
| MADAM provenance | VDL modulo width decode documented and derived where possible; wide-mode widths remain interoperability data. |
| Kernel diagnostics | Writes to MADAM `ID` are captured as the OS kernel debug stream and exposed in the CLI JSON (`diag`), which makes OS boot messages visible. |
| PC trace | The trace ring now evicts, so `--trace-pc` is bounded by its limit instead of growing without bound. |
| Frontend | RetroArch 1.22.2 loads the release core; Psychic Detective Disc 1 renders its boot splash at 2400 frames (960x720 screenshot, 98.27% non-black). D no Shokutaku Disc 1 stays on the boot/OS screen. |
| Boot status | Before the round-15 CD fix the OS retried the shell launch 20 times and hung in `give up` (53 CD commands). The XBUS poll register is now one shared latch that powers on as `0x0F` (matching the FiveDo reference trace), the drive FIFO window is not gated by the selected device, and `0x02`/`0x85`/`0x09` are answered: the OS now passes the give-up loop, reaches the drive-init sequence and issues 78 CD commands. The next blocker is a wait after the `0x80` data-path-check sequence. Game boot is still not reached; FiveDo boots the same BIOS/disc further. |
| License verdict | Unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`; see `docs/license-audit.md` 16.7. |

## Round 14 results

Round 14 ran large parallel development at HEAD `6e5ee23` on
`mao2009/bullhead` (Draft PR #1).

| Item | Result |
|---|---|
| XBUS device gating | The CD-ROM answers only for XBUS device 0; device `0x0F` is the controller with its own poll/status/READ_ID path; other devices are absent. Before this the OS device table held 14 phantom drives (the reference holds only device 0). |
| R-01 / R-02 | One documented CD status-byte rule; `0x82`/`0x00` replay the last command status; explicit media presence; media-change raise/clear unified. |
| R-03 | Per-CEL work budget covers perspective texels and scanline rows, not only drawn pixels. |
| R-05 | `d-a.out` / `pd-diag.out` run logs removed and ignored. |
| R-06 | DSP registers decode only in the low 1 KiB window; semaphore handshake modelled. |
| R-07 | CD sub-word byte lanes; width-independent XBUS DMA trigger; short DMA no longer padded with zeros and no longer claims completion. |
| Security | Save-state media paths confined to the allowed root; MCP memory-tool address truncation rejected; ZMD MODE1/2048 sector shift fixed; CEL denial-of-service bounded. |
| CPU | ARMv3 halfword-store encodings trap as undefined; spec-derived differential and semantics tests. |
| MADAM/VDL | Colors-only control word, 5-bit palette window, background channel truncation, CCoB video-memory bound. |
| Libretro | Clamped video dimensions, negotiated pixel format, joypad mapping, audio remainder, FFI guards. |
| License | `CONTRIBUTING.md` + `DCO` added; provenance ledger updated. No LICENSE file and no `license` field remains an Owner decision; verdict unchanged `MIT_ADOPTION_PENDING_LEGAL_REVIEW`. |
| Tests | `cargo test --workspace`: 351 passed, 0 failed. |
| Frontend | RetroArch 1.22.2 loads the release core and runs 1200 frames of Psychic Detective Disc 1 (exit 0, non-black output). |
| Independent review | 0 MERGE_BLOCKER; 3 MEDIUM and 5 MINOR findings, MEDIUMs fixed with tests. |

Boot status: the OS boots, shows the disc banner, reads 137 sectors of the
in-disc OS and then stops. The reference at the same point continues with
`0x02/0x8B/0x8C/0x8D/0x85/0x09` and streams the game in 24-sector reads;
RePlay3DO instead repeats `READ_ID`/last-status polls and never loads
`LaunchMe`. The next blocker is the OS wait on XBUS device-1 status after the
OS image load.

## Round 10 results

| Item | Result |
|---|---|
| First divergence cause | CD-ROM poll returned 0 during a READ transfer (the 0x530 branch is `BLNE`, Z-flag only, not a signed `BLT`) |
| CD-ROM poll | Reports data-ready/status-ready; Boot ROM drains real sectors |
| CD-ROM FIFO width | Byte-wide for 32/16-bit reads (guest drain loop is `LDR` + `STRB`) |
| Sectors consumed | 137 by frame 1200, 0 XBUS DMA |
| OS load | In-disc OS (`Sherry`/`Operator`/`FileSystem`) present in RAM; control transfer to DRAM confirmed |
| CPU stall | Early-OS FIQ loop fixed (CLIO timer layout, VINT0/VINT1 bits); CPU now runs the OS |
| `0x83` READ_ID | Not the first-divergence cause (refuted), but the OS now issues it and it remains unsupported |
| Game boot | Not reached |
| RetroArch | Core loads and runs 600 frames under RetroArch 1.22.2 (headless Xvfb/llvmpipe) |
| Similarity v2 | 0 whole-file flags, 1 local flag (0.649, normalization false positive), fixtures 6/8 expected, 0 false positives |

## Round 9 results

| Item | Result |
|---|---|
| Poll register | Split into control (power-on 0x80, clear-on-write) and response-pending state |
| Zero command | Returns the observed 0x82 response |
| Divergence method | Aligned instruction windows after the fifth command packet |
| First divergence | 35,143 instructions after the packet: reference branches at PC 0x530 on a driver state variable; RePlay3DO falls through |
| CD commands | 8 by frame 1200 |
| Sector consumption | 0 |
| OS load | not reached |

## Build results

| Command | Result |
|---|---|
| `cargo build --workspace` | PASS |
| `cargo build --release --workspace` | PASS |
| `cargo test --workspace` | PASS |
| `cargo fmt --all --check` | PASS |
| `cargo clippy --workspace --all-targets` | PASS with warnings |

## Remaining blockers

1. CD-ROM response stream: the driver state differs after the read packet.
2. OS load and game boot.
3. Legal review of the FreeDO/Opera knowledge clause.
4. Owner decisions: license, merge/tag/release, advisories.

## Elapsed time

See the final report.
