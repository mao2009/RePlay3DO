# License and Code Provenance Audit

RePlay3DO `v0.1.0-alpha.1`, audited at HEAD `3887490` (round 4, 2026-12-22).
The first inventory was taken at `27e0b39`; it was re-run at `3887490`
(67 tracked files, 11 commits, largest Git blob 44 KB, no binary/ROM objects).

This audit supports the Owner's MIT-adoption decision. It is an engineering
audit, not legal advice, and it does not finalize the license.

## 1. Scope and method

In scope:

* every tracked Rust source, test, script and document (67 tracked files),
* `Cargo.toml` / `Cargo.lock` and all direct and transitive dependencies,
* the full Git history (11 commits),
* the build artifacts (`replay3do`, `replay3do-gui`,
  `libreplay3do_libretro.so`),
* the reference projects consulted while implementing.

Out of scope: BIOS/ROM/game data (none is distributed), the Analyzer-rs
repositories themselves, and legal interpretation.

Methods: file-type and size inventory of the worktree and of every Git object,
text search for copyright/SPDX/embedded blobs, `cargo metadata` license
extraction, `cargo-deny` (licenses, bans, sources, advisories), development
record review, and independent review.

## 2. Reference sources and their licenses

| Source | Version / commit | License | How it was used |
|---|---|---|---|
| Opera / opera-libretro (`libretro` and Owner fork) | local `ff40046` worktree | FreeDO modified LGPL with non-commercial notes (see its `LICENSE`): non-commercial use must give full credit; commercial use needs owner approval | Behavioural specification reference (memory map, register offsets, boot observations). No code copied. |
| Opera Boot (`trapexit/opera-boot`) | 131072-byte ROM, sha256 `6cbd0664...` | GPL-2.0-only | External Boot ROM used only as a local test ROM. Never bundled. |
| FreeDO / 4DO | as cited by Opera | FreeDO modified LGPL / GPL-2.0 for 4DO parts | Historical reference through Opera's documentation. No local copy used in this round. |
| 5DO | `/home/loach/opt/5do` | FreeDO modified LGPL (+ GPL-2.0 game database) | Comparison reference only. No code copied. |
| 3DO hardware documentation / patents | public | facts are not copyrightable | Hardware facts (memory map, devices). |
| ARM architecture | public architecture descriptions | - | CPU semantics. No ARM code copied. |
| libretro API | public ABI documentation | - | Re-declared in Rust; `libretro.h` was not copied into the tree. |
| ZMD spec / `zmd-core` | 0.1.0 (crates.io) | MIT | Dependency. |
| CHD / `chd-rs` | 0.1.1 (crates.io) | BSD-3-Clause | Dependency. |

## 3. Code provenance ledger

| Component | Origin | Classification |
|---|---|---|
| All `crates/**/*.rs` | authored in this project (AI-assisted, supervised), no vendored code | `MIT_COMPATIBLE` |
| Hardware constants, register offsets, memory map | public 3DO documentation, cross-checked by observing Opera | `MIT_COMPATIBLE` (facts); `NOTICE_REQUIRED` for the Opera/FreeDO credit |
| Boot/disc-swap evidence (Psychic Detective, NVRAM) | Opera verification artifacts under `~/opera-verify` | `NOTICE_REQUIRED` |
| `Cargo.lock` dependencies | crates.io | `NOTICE_REQUIRED` (kept under their own licenses) |
| Opera Boot ROM | external `/tmp` file | `NOT_APPLICABLE` to the distributed code |
| BIOS / game / NVRAM / save-state data | user supplied, never committed | `NOT_APPLICABLE` |

Evidence: no C/C++ sources, third-party headers or vendored directories are
tracked; `git grep` finds no `include_bytes!`/`include_str!`; the largest Git
blob is a 44 KB Rust source file; no embedded byte arrays other than test
patterns generated in code.

Limitations: no automated cross-language similarity scanner was available
(ScanCode, REUSE and code-clone tools are not installed), so the provenance
conclusion rests on the development record and repository inventory, not on
automated similarity detection. AI-assisted code is original output but its
provenance in the model-training sense cannot be proven; this is recorded as a
limitation, not used as a safety argument.

## 4. Opera Boot separation

* Opera Boot is a standalone GPL-2.0-only Boot ROM, not HLE.
* It is **not** embedded in RePlay3DO: no copy in the worktree, history or
  artifacts; `git grep opera-boot` matches documentation text only.
* It is loaded through the ordinary user-supplied `--bios` path, like any
  external BIOS.
* No Opera Boot source was ported.
* It was used locally for verification only and is not redistributed.
* Therefore RePlay3DO is not a derivative work of Opera Boot, and its GPL
  terms do not automatically extend to RePlay3DO. This is an engineering
  assessment, not a legal opinion. The Owner should keep Opera Boot out of any
  release artifact.

## 5. Dependency license inventory

154 third-party packages in `Cargo.lock`. All are permissive or permissively
selectable:

| License expression | Packages |
|---|---|
| MIT OR Apache-2.0 (or equivalent dual forms) | ~130 |
| MIT | 29 |
| BSD-3-Clause | 3 (including `chd-rs`) |
| Apache-2.0 | 3 |
| Zlib | 2 |
| Unicode-3.0 (with MIT/Apache) | 2 |
| ISC | 1 |
| Unlicense OR MIT | 1 |
| MIT OR Apache-2.0 OR LGPL-2.1-or-later | 1 (MIT selected) |
| Others (0BSD, Zlib variants, BSD-2-Clause) | remainder |

No copyleft-only dependency is linked into RePlay3DO. `cargo-deny check
licenses` reports no third-party license failure; the only failures are the 11
first-party crates that intentionally have no `license` field yet.

Direct dependencies: `serde`, `serde_json`, `thiserror`, `clap`, `bincode`,
`crc32fast`, `base64`, `zmd-core` (MIT), `chd-rs` (BSD-3-Clause), `minifb`
(MIT/Apache-2.0), `font8x8` (MIT), `tempfile` (test, MIT/Apache-2.0).

## 6. Git history and artifact audit

* 9 commits, all from this development line.
* No blob larger than 44 KB.
* No BIOS, Boot ROM, game disc, NVRAM, save state, archive, image or audio
  file in any commit or in the working tree.
* No hidden third-party code copy: every tracked file is text and was written
  in this project.
* No secrets, credentials or tokens were found.
* `file` misclassifies several `.rs` files as "C source"/"assembler source";
  they are Rust text files (verified by extension and content).

## 7. Findings and remediation

| ID | Item | Severity | Classification | Status |
|---|---|---|---|---|
| LA-01 | Project has no `license` field / LICENSE file | High | `NOT_APPLICABLE` until the Owner decides | Pending Owner |
| LA-02 | Opera/FreeDO knowledge credit and non-commercial clause | Medium | `NOTICE_REQUIRED` / `PROVENANCE_REVIEW_REQUIRED` | Credited in `THIRD_PARTY_NOTICES.md`; legal review pending |
| LA-03 | `bincode` unmaintained (RUSTSEC-2025-0141) | Medium | supply chain, not license | Follow-up: evaluate `postcard`/`bincode 2` |
| LA-04 | `zip` advisories (RUSTSEC-2026-0367/0368/0369/0429/0545/0548) reachable through `zmd-core` | High | supply chain, not license | Follow-up: `zmd-core`/`zip` update; do not open untrusted ZMD files until then |
| LA-05 | AI-assisted provenance is not formal proof of independent creation | Info | `PROVENANCE_UNKNOWN` (training-data sense) | Recorded limitation |
| LA-06 | Automated similarity scanning not available | Info | audit limitation | Recommend ScanCode/similarity tooling later |

No `LICENSE_CONFLICT` was found in the distributed code or its dependencies.

## 7b. Post-review remediation

| Review item | Action |
|---|---|
| LR-01 (HEAD pin) | Inventory re-run at `3887490`; figures above updated. |
| LR-02 (no license texts) | `THIRD_PARTY_LICENSES.md` generated from the cargo registry sources (154 packages, 1.4 MB); `THIRD_PARTY_NOTICES.md` references it. Five packages ship no license file in their crate source (`r-efi`, `sdl2-sys`, `winapi-i686-pc-windows-gnu`, `winapi-x86_64-pc-windows-gnu`, `zmd-core`); their metadata expressions are recorded instead. |
| LR-03 (verdict too strong) | Headline changed to `PROVENANCE_REVIEW_REQUIRED`; MIT remains the direction. |
| LR-04 (aggregated inventory) | `docs/dependency-licenses.md` now lists every package; the MIT election for dual-licensed crates is recorded in the notices. |
| LR-05 (MPL in allow list) | MPL-2.0 removed from `deny.toml`; an MPL dependency now needs an explicit Owner exception. |
| LR-06 (cargo-deny not in CI) | A `cargo deny check licenses bans sources advisories` job was added to CI and named in the verification report. |

## 8. MIT adoption assessment

**Recommendation: `PROVENANCE_REVIEW_REQUIRED` - MIT is the recommended direction, pending the LA-02 legal review.**

Basis:

* all Rust code is original to this project and can be released under MIT,
* all linked dependencies are permissive or permissively selectable and keep
  their own licenses and notices; MIT does not replace them,
* no copyleft or proprietary code is linked,
* Opera Boot is external and not distributed,
* third-party notices are recorded (`THIRD_PARTY_NOTICES.md`,
  `THIRD_PARTY_LICENSES.md`).

Caveats the Owner must weigh before the final decision:

* the Opera/FreeDO "knowledge" credit and commercial-use question
  (`LA-02`) may need legal interpretation,
* the supply-chain advisories `LA-03`/`LA-04` should be tracked,
* this audit is not legal advice and no automated similarity scan was run.

The Owner's MIT decision has not been applied: no LICENSE file and no
`license` field were added by this audit.

## 9. What was not verified

* Automated code-similarity or clone detection against Opera/FreeDO/5DO.
* Full SPDX review of every transitive crate's files (licenses were read from
  package metadata, not from each file header).
* Binary-level comparison of build artifacts against dependencies.
* Legal enforceability of the FreeDO non-commercial clause.
* The Analyzer-rs repositories' own licensing (outside this project).

## 10. Feedback for license-analyzer-rs

What existing tools automated: dependency license extraction (`cargo
metadata`), policy checking (`cargo-deny`), advisory lookup, file/blob
inventory (`git cat-file`, `file`).

What stayed manual: cross-language provenance judgement, distinguishing
"studied as a reference" from "translated", hardware-fact vs expression
classification, Boot ROM separation, and the final MIT recommendation.

Gaps observed: no installed tool cross-checks *knowledge-derived* constants
against reference sources; no tool distinguishes external test ROMs from
bundled code; `cargo-deny` cannot exclude first-party unlicensed crates.
Suggested CLI/MCP capabilities (from actual needs): a provenance ledger with
per-item classification, a "reference observed, not copied" evidence field, an
external-asset check for release artifacts, and SPDX/NOTICE generation.
Regression-test candidates: the `file` misclassification of `.rs` files, the
first-party-unlicensed case, and advisory reachability through a dependency.
