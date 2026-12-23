# Development Progress

Updated: 2026-12-23 (round 16)

## Current phase

Round 10: Boot ROM now loads and starts the in-disc 3DO OS. Candidate on
`mao2009/bullhead` (Draft PR #1).

## Round 21 results (D lane)

Round 21 continues from `4a9c040`; the analyzer is pinned at `b8ee92c`.

| ID | Verdict | Evidence |
|---|---|---|
| R20D-01 build manifest tampering | **FIXED (local consistency)** | `manifest_field_problems` re-checks profile vs stamp, artifact size/hash, tree, command, features/offline and forbids a reproducible-build claim; `--self-test` mutates each field. Hash equality still does not prove a trusted builder: no signed attestation exists. |
| R20D-02 JSON duplicate keys | **FIXED (gate)** | `object_pairs_hook` rejects duplicates at any depth; tests for top-level, nested and severity duplicates. Rust `serde_json` keeps the last value; it is not a trust boundary and the gate re-validates. |
| R20D-03 MCP save_state TOCTOU | **PARTIAL** | Path-based temp file + atomic rename; parent-directory swap remains. Documented, not claimed fixed. |
| R20D-04 MCP load_game TOCTOU | **PARTIAL** | Media opens are path based with `allowed_root`; `load_state` is descriptor-verified on Linux. Remaining window documented. |
| R20D-05 SaveState v5 B/C consistency | **BLOCKED on integration** | The D base has SaveState v4. v5, frame anchors and CD request id belong to B/C HEADs; compatibility must be settled by the integration Supervisor with real binaries. D's restore-atomicity contract is documented in the handoff. |
| R20D-06 ZMD multi-media restore | **PARTIAL** | Selection semantics and failure atomicity are tested; a ZMD multi-media restore test still needs a public/ test-only ZMD writer upstream. |
| R20D-07 identity-duplicate diff | **FIXED** | Exact fingerprints are matched first and each entry is consumed once; multiple entries per identity are no longer collapsed. |
| R20D-08 report schema version | **FIXED (policy)** | `docs/schema-policy.md` defines report schema, fingerprint and baseline versions, compatibility, migration and rejection. Report schema stays 1 with the documented rationale. |
| R20D-09 oversize file truncation | **FIXED** | MCP reads `limit + 1` and rejects oversize input; the core reader already rejected it. |
| R20D-10 CI trust boundary | **PARTIAL / classified** | The failing job's trusted-base `check` exits 1 (findings), which the job treats as failure. It is not a permission bug; no approval gate was removed. Owner must decide between a baseline/diff policy, accepting exit 1, or bootstrap approval. |
| R20D-11 Miri small tests | **PARTIAL** | A header-only save-state test passes under Miri (0.22 s); the full suite remains impractical (2 MiB RAM + postcard). |
| R20D-12 latest D integration | **PARTIAL** | `docs/handoff-d-lane.md` records HEADs, conflicts, compatibility conditions and required tests. Integration with PR #12/#13/#14 is the next Supervisor's task. |

## Round 20 results (D lane)

Round 20 continues from `53c799b` on `mao2009/r19-d-quality` (analyzer pinned at
`a4e49d9`, PR `mao2009/license-analyzer-rs#7` stacked on #6). Subagents were
available; the independent reviewer ran as a separate read-only agent.

| Item | Result |
|---|---|
| R19D-CR01 fingerprint normalization | **FIXED.** Fingerprint encoding v2 is domain-separated and length-prefixed (`license-analyzer-rs`). Separator characters, NUL, newlines, empty strings, Unicode, array boundaries, field moves and `None` vs `""` are regression-tested. The RePlay3DO baseline schema v3 stores `fingerprint_version`, identity and the full content record; legacy baselines are migration input only and their approvals are never carried over. |
| R19D-CR02 formal build provenance | **FIXED (tooling).** `scripts/build-provenance.py build/verify` records repository, full commit/tree, HEAD and dirty state before/after, tracked-source digest, Cargo.lock digest, rustc/cargo/target triple, profile/features/command, artifact SHA-256 and build stamp. Verify rejects another commit, dirty tree, changed source/lock/toolchain, swapped binary and tampered manifest. It does not claim bit-reproducible builds; covered/uncovered inputs are listed. The RePlay3DO gate now requires a verified manifest in gate mode. |
| R19D-CR03 diagnostic identity | **FIXED.** `identity` (rule + subject + detected) is separate from `fingerprint` (exact content). Evidence and references are treated as unordered sets; ordered prose is not. The gate classifies added / resolved / changed / relocated / unchanged and explicitly reports an invalidated approval. |
| R19D-CR04 schema/compatibility | **DECIDED, PARTIAL.** `analysis.fingerprint_version = 2` and diagnostic `identity` are required; baseline schema is v3. Report `SCHEMA_VERSION` stays `"1"` with a written rationale (unreleased project, additive fields for deserialization, consumer pins commit + binary SHA-256). A version bump is a follow-up. |
| R19D-CR05 save-state safety | **FIXED/strengthened.** `media_selection` remains an index inside the selected disc; the single-disc, multi-disc, ejected, 1-path-many-media, out-of-range, missing media, outside-root and symlink-escape cases are tested; failed restores leave CPU/RAM/devices/media/frames unchanged. A ZMD multi-media restore test is still missing because the ZMD writer is not public. |
| R19D-CR06 fuzzing/Miri | **PARTIAL.** Seeded `savestate_decode` reached 2025 edges (1,183,412 execs, 900 s, no crash) versus 29 edges from random starts. Four new analyzer targets (fingerprint, structured document, provenance, contract) ran 900 s each with no crash (438 / 4744 / 3049 / 3353 edges). Miri passes the 9 fingerprint tests; the full save-state suite is too slow under Miri (2 MiB RAM + postcard), with 11 tests timing out. |
| R19D-CR07 MCP security | **PARTIAL.** Threat model documented (local vs exposed). `load_state` now opens once and verifies the descriptor target (`/proc/self/fd`) is inside the allowed root on Linux, then reads that same descriptor with a bounded size. Save/media paths keep a documented residual race; no `openat2` yet. |
| License gate | **FAIL maintained: FAILED (8)** - 7 unapproved LIC024 (first-party crates without a license field) and no contract check. No exemption was granted. `cargo deny check licenses` fails on the same crates. |
| PR dependency analysis | PR #6 = one commit (`403e9e0`) on main; PR #7 = seven commits stacked on it. Overlapping files are intentional (`build.rs`, `detect.rs`, `diagnostic.rs`, `provenance.rs`). Main has not moved, so no rebase is required. CI: all jobs pass except "contract change (trust boundary)" on both PRs (bootstrap/trust-boundary setup, documented in `ci-trust-boundary.md`). |
| A/B/C integration | **VERIFIED for compile/tests.** Merge-tree showed only documentation conflicts (A: progress; C: license-audit + progress). A detached integration tree (A `83261cb`, B `02b779f`, C `8fd6bde`, D HEAD) with documentation conflicts resolved to D compiled and passed 497 tests. Verification branch `mao2009/r20-integration-verify` was pushed. Game boot was not attempted. |
| Generic backport | **PARTIAL.** Done in `license-analyzer-rs` (fingerprint identity, report identity, strict schema, provenance manifest, structured documents, ledger error classes). Other analyzer-rs repositories, BiosDevKit and the BIOS repos were not modified in this round. |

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
| license-analyzer-rs pin | `b8ee92c6e52854597c7bc102888edabd04d00bcf` (Draft PR #6), release profile, binary SHA-256 `3d9855ce611232c7411936cb6e50f5688a1ff1958ee32509576f08ddd4289c32`. |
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
