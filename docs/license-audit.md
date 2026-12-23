# License and Code Provenance Audit

RePlay3DO `v0.1.0-alpha.1`, audited through round 11 (2026-12-22); §15 and §16
are the later measured rounds, and §16.6 is the round-14 re-verification at
HEAD `a93a109`.
Round-5 start HEAD: `15646fd`. Review SHA: `af7a1a8`. This document is
committed after the review SHA, so the final HEAD is the commit containing it.
The first inventory was taken at `27e0b39`; it was re-run at `3887490` and again
for round 5 (67 tracked files before the round-5 documents, 12 commits at
`af7a1a8`, largest Git blob 44 KB, no binary/ROM objects).

This audit supports the Owner's MIT-adoption decision. It is an engineering
audit, not legal advice, and it does not finalize the license.

## 1. Scope and method

In scope:

* every tracked Rust source, test, script and document (67 tracked files),
* `Cargo.toml` / `Cargo.lock` and all direct and transitive dependencies,
* the full Git history (12 commits at the review SHA),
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
| All `crates/**/*.rs` | authored in this project (AI-assisted, supervised), no vendored code | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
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

* 12 commits at the review SHA, all from this development line.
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
| LR-01 (HEAD pin) | Inventory re-run at `3887490` and at `af7a1a8`; figures above updated. |
| LR-02 (no license texts) | `THIRD_PARTY_LICENSES.md` generated from the cargo registry sources (154 packages, 1.4 MB); `THIRD_PARTY_NOTICES.md` references it. Four packages still ship no license file in their crate source (`r-efi`, `winapi-i686-pc-windows-gnu`, `winapi-x86_64-pc-windows-gnu`, `zmd-core`); their metadata expressions are recorded instead. `sdl2-sys`' bundled SDL text is now included after the generator was extended to search subdirectories. |
| LR-03 (verdict too strong) | Headline changed to `PROVENANCE_REVIEW_REQUIRED`; MIT remains the direction. |
| LR-04 (aggregated inventory) | `docs/dependency-licenses.md` now lists every package; the MIT election for dual-licensed crates is recorded in the notices. |
| LR-05 (MPL in allow list) | MPL-2.0 removed from `deny.toml`; an MPL dependency now needs an explicit Owner exception. |
| LR-06 (cargo-deny not in CI) | A `cargo deny check licenses bans sources advisories` job was added to CI and named in the verification report. |

## 8. MIT adoption assessment

**Recommendation: `PROVENANCE_REVIEW_REQUIRED` - MIT is the recommended direction, pending the LA-02 legal review.**

Basis:

* no whole-file copy of reference code was found, but reference-derived expression remains in the DSP shifter table and the CLIO CSTAT write composition (§16.1). Technical independence is not established for those items; they stay `PROVENANCE_REVIEW_REQUIRED`. Similarity scans are screening measurements, not proof,
* MIT is technically supportable for the original expression only if the FreeDO/Opera knowledge clause is not binding (see LA-02 and §13.4),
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
* this audit is not legal advice; the similarity scans are screening measurements, not proof of independence.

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

## 11. Round 5 additional audit (CR-R4-L01..L04)

### CR-R4-L02: audit target record

| Field | Value |
|---|---|
| Repository / branch | mao2009/RePlay3DO, `mao2009/bullhead` |
| Start HEAD | `15646fd` |
| Tracked files | 67 before the round-5 documents |
| Commits | 11 before the round-5 commit |
| Largest Git blob | 44 KB Rust source |
| Round-5 diff | XBUS register direction, CLIO/XBUS fixes, documents |
| Method | `git ls-files`, `git rev-list --objects --all`, `cargo metadata`, `cargo deny` |

The final HEAD is the commit containing this document. Inventory commands are
listed in §1 so they can be re-run at any SHA.

### CR-R4-L01: per-subsystem provenance comparison

Manual comparison against Opera's C sources was performed for the subsystems
below. This manual comparison is a documented limitation, not a clean bill
of health; §14 records the automated screening scan run in round 10.

| Subsystem | Reference | RePlay3DO | Independence evidence | Classification |
|---|---|---|---|---|
| ARM60 | `opera_arm.c`, giant C switch, macros, `CPU.USER`/`CPU.CASH` arrays | `replay3do-cpu/src/arm.rs`, one Rust method per instruction class, `Mode` enum, banked arrays | different decomposition, identifiers, comments and control flow; semantics from the ARM architecture | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| MADAM/CEL | `opera_madam.c`, full CEL pipeline | `replay3do-madam/src/lib.rs`, simplified VDL/CCoB blitter | different structure and a documented subset | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| CLIO | `opera_clio.c`, FIFO/DMA/timer state machine | `replay3do-clio/src/lib.rs`, register window, simple timers | different model | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| DSP | `opera_dsp.c`, 1520-line interpreter with precomputed tables | `replay3do-dsp/src/lib.rs`, tag-based ALU subset | no tables or code copied; field layout from hardware behaviour | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| CD-ROM/XBUS | `opera_cdrom.c`, `opera_xbus*.c` | `replay3do-core/src/cdrom.rs`, simplified 3DO packet model | different structure and scope | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| DMA | `clio_handle_dma` | `DeviceBus::xbus_dma` | behaviour observed, code different | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| Constants / tables | register offsets, memory map | same numeric values where hardware defines them | facts from public hardware docs, not expression | `MIT_COMPATIBLE` (code) / `PROVENANCE_REVIEW_REQUIRED` (legal) |
| Boot handling | `opera_bios.c` table, `opera_boot.h` | no Boot code; external ROM path | no Boot code in the tree | `NOT_APPLICABLE` |

AI-assisted code: the Rust was generated in this project under supervision.
That says nothing about model training data; the limitation is recorded in
§3/§9 and is not used as a safety argument.

### CR-R4-L03: FreeDO/Opera commercial conditions

Summary of the FreeDO/Opera `LICENSE`, followed by the verbatim excerpt (the
LICENSE file lives in the opera-libretro worktree, outside this repository, at
`/home/loach/src/opera-libretro/LICENSE`; it starts with
"Opera / FreeDO licensing"):

* owners may develop closed-source derivative work,
* non-commercial uses of the sources **or knowledge obtained by studying or
  reverse engineering** must carry full credits,
* commercial uses of the sources **or knowledge** are forbidden without
  owners' approval,
* these notes take precedence over the GNU LGPL.

Verbatim excerpt:

```
*   The owners and original authors of the FreeDO have full right to
*   develop closed source derivative work.

*   Any non-commercial uses of the FreeDO sources or any knowledge
*   obtained by studying or reverse engineering of the sources, or
*   any other material published by FreeDO have to be accompanied
*   with full credits.

*   Any commercial uses of FreeDO sources or any knowledge obtained
*   by studying or reverse engineering of the sources, or any other
*   material published by FreeDO is strictly forbidden without
*   owners approval.

The above notes are taking precedence over GNU LGPL in conflicting
situations.
```

Classification of our activities:

| Activity | Classification | Consequence |
|---|---|---|
| Using public 3DO/ARM hardware documentation | not FreeDO-derived | no FreeDO obligation |
| Observing hardware behaviour through Opera (traces, save states) | knowledge obtained by studying the reference | credit given; commercial-use question flagged |
| Reading Opera source for register maps | knowledge from the source | credit given; commercial-use question flagged |
| Direct code copy | not done | - |
| Substantive translation | not done | - |
| Executing Opera Boot as a separate external ROM | separate program | GPL-2.0-only applies to the ROM, not to RePlay3DO |

Whether the "knowledge" clause restricts independently written code, and
whether it is enforceable, is a legal question. This audit does not decide it;
it records the facts, credits the authors, and asks for Owner/legal review.

### CR-R4-L04: packages without license files

| Package | Version | Official source | License expression | Copyright / text |
|---|---|---|---|---|
| r-efi | 7.2.0 | github.com/r-efi/r-efi | MIT OR Apache-2.0 OR LGPL-2.1-or-later | metadata only in the crate source; MIT elected by RePlay3DO |
| sdl2-sys | 0.38.1 | github.com/rust-sdl2/rust-sdl2 | MIT AND Zlib | bundled `SDL/LICENSE.txt` is now included in the bundle; the crate's own MIT text is in the upstream repo |
| winapi-i686-pc-windows-gnu | 0.4.0 | github.com/retep998/winapi-rs | MIT/Apache-2.0 | shim crate, no license file; upstream text; not in Linux artifacts |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | github.com/retep998/winapi-rs | MIT/Apache-2.0 | same |
| zmd-core | 0.1.0 | github.com/mao2009/zmd-rs | MIT | MIT text in the zmd-rs workspace (`Copyright (c) 2026 loach`) |

`THIRD_PARTY_LICENSES.md` reproduces every license text found locally (including
bundled subproject texts) and marks the remaining sections with their metadata
expression. They are not silently treated as unlicensed.

## 12. ZMD / zip advisory assessment

* `zip` version: **2.6.1** (via `zmd-core 0.1.0`).
* Affected: `RUSTSEC-2026-0367`, `-0368`, `-0369`, `-0429`, `-0545`, `-0548`.
  Patched versions: `>= 9.0.0` (and `>= 9.0.5` for `-0548`).
* The advisories concern `ZipArchive::extract` / `ZipStreamReader::extract`
  (SUID bits, symlink targets, permissions through symlinks, abort on a large
  declared size, unauthenticated AES entries, local-header name mismatch).
* Reachability in RePlay3DO: our media layer uses bounded random access
  (`ZmdArchive::read_at`/`read_range`), not `extract`. The vulnerable extraction
  APIs are not called by any API we use directly; `zmd-core`'s internals were
  not inspected, so the read path itself is not proven safe. Until `zmd-core` updates:
  - do not process untrusted ZMD files (KI-027),
  - do not call ZMD extraction APIs from RePlay3DO.
* Permanent removal of ZMD or a format change is out of scope; the fix belongs
  upstream in `zmd-core`/`zip`.

`bincode` 1.3 is unmaintained (`RUSTSEC-2025-0141`, no patch available); tracked
as KI-028 for a future format change.

## Appendix: provenance comparison notes

These notes record what was compared by hand. They are not a similarity scan.

| Subsystem | Reference files read | Key differences observed |
|---|---|---|
| ARM60 | `libopera/opera_arm.c` | Reference: one large C switch on `(cmd >> 24) & 0xF`, macros (`ARM_MUL_MASK`, `ARM_SDS_SIGN`), `CPU.USER[]`/`CPU.CASH[]` arrays and a `cond_flags_cross` table. RePlay3DO: Rust `Arm60` struct, `Mode` enum, separate methods (`data_processing`, `single_transfer`, `block_transfer`, `mul`, `swap`, `branch`, `try_mrs_msr`), no shared identifiers, comments or tables. |
| MADAM/CEL | `libopera/opera_madam.c` | Reference: full C CEL pipeline with many bitfield structs. RePlay3DO: a small register file plus a simplified VDL walker and CCoB blitter; the supported subset is documented. |
| CLIO | `libopera/opera_clio.c` | Reference: FIFO/DMA/timer state machine with C structs. RePlay3DO: register window, two interrupt pairs, simple down-counters. |
| DSP | `libopera/opera_dsp.c` | Reference: 1520-line interpreter with precomputed `INSTTRAS` tables. RePlay3DO: tag-based fetch with a small ALU/shifter subset; no table was copied. |
| CD-ROM/XBUS | `libopera/opera_cdrom.c`, `opera_xbus*.c` | Reference: full drive state machine. RePlay3DO: 3DO packet protocol over a simplified FIFO model. |
| DMA | `clio_handle_dma` | RePlay3DO: `DeviceBus::xbus_dma` bounded by the writable region. |
| Boot | `opera_bios.c`, `opera_boot.h` | RePlay3DO has no Boot code; the external ROM is run through the normal BIOS path. |

AI-assisted code caveat: the Rust was produced in this project under
supervision. This is a statement about origin, not a legal conclusion.

## 13. Round 7 deep audit (independent review results)

Two independent read-only reviews were run in parallel: a license review and a
cross-language provenance comparison. The reviews had no shell access; their
conclusions are source-reading based.

### 13.1 Reference license facts

* Opera LICENSE (local checkout `ad9d717a`, not `ff40046`): FreeDO modified
  LGPL plus the knowledge/commercial notes, and a trapexit contribution grant
  of LGPL-2.1-or-later that does not replace the inherited terms.
* 5DO reproduces the FreeDO notice and adds that commercial use of the
  FreeDO-derived code requires prior written approval and that non-commercial
  use must credit FreeDO, 4DO and Opera/libopera.
* 4DO's own LICENSE is **not available locally**; its terms are unverified.
* Opera Boot is GPL-2.0-only and external; running it does not extend GPL to
  RePlay3DO, and it is not distributed.

### 13.2 Activity classification (technical, not legal)

| Activity | Status under the FreeDO/Opera text as written |
|---|---|
| Public hardware specifications | not FreeDO material |
| Observing emulator behaviour | ambiguous; plausibly "knowledge" - LEGAL_REVIEW_REQUIRED |
| Reading source | explicitly covered by the knowledge clause |
| Copying / translating code | covered by the LGPL and the notes; MIT incompatible |
| Executing the external Opera Boot ROM | separate program; no GPL effect on RePlay3DO |

No code copying or translation was found. Whether the knowledge clause can
restrict independently written code is a legal question and is not decided
here.

### 13.3 Provenance comparison (manual, no similarity scanner)

Counts across ARM60, MADAM/CEL/VDL, CLIO, DSP, CD-ROM/XBUS, DMA, constants and
boot handling:

| Classification | Count |
|---|---|
| HARDWARE_FACT | 15 |
| GENERIC_PATTERN | 3 |
| SUSPICIOUS_SIMILARITY | 5 |
| LIKELY_COPY | 0 |

The five suspicious items (not proven copying, not cleared):

1. ~~`0xBADACCE5` unmapped-read sentinel~~ (a FreeDO-invented value, not
   hardware): round 10 replaced it with a documented RePlay3DO convention
   (`0xFFFF_FFFF` open-bus value plus unmapped-read counters in `bus.rs`).
   Closed as a provenance item; the replacement is not hardware-confirmed.
2. DSP barrel-shifter case pairing, clip constants and the `8/24` expression.
3. DSP ALU case grouping and order.
4. CLIO CSTAT write sequence (hardware-forced semantics, line-for-line
   composition).
5. ROM fetch cost 17 derived from the reference's 35/2 (acknowledged in a
   comment).

These are documented as `PROVENANCE_REVIEW_REQUIRED`. No `LIKELY_COPY` was
found. The round-10 screening scan (§15) found no whole-file containment
above the 0.30 threshold (with the 128-token minimum) and one local-match flag (`cpu/src/lib.rs`, 0.649,
manual confirmation: a 12-line re-export list matched against identifiers in
structure mode, not a translation). A token-window scan cannot prove
independence, so the five items stay open.

### 13.4 MIT verdict

**`MIT_ADOPTION_PENDING_LEGAL_REVIEW`** (technical independence: positive;
legal eligibility: unresolved).

Reasons:

* The Rust expression appears original and can carry MIT as a copyright
  matter; dependencies are all permissive and keep their notices.
* MIT grants commercial use and sublicensing. If the FreeDO/Opera knowledge
  clause is enforceable against this development, an MIT grant could exceed
  the rights held. That is the open legal question.
* If legal review finds the clause binding: `MIT_ADOPTION_PENDING_PERMISSION`
  (needs written approval) or `MIT_ADOPTION_POSSIBLE_WITH_REMEDIATION`.
* If it finds the clause inapplicable or unenforceable:
  `MIT_ADOPTION_RECOMMENDED`.
* It is not `MIT_ADOPTION_NOT_SUPPORTED`: no confirmed copyright conflict
  exists in the distributed tree.

Additional notice gap found and fixed: Antonio SJ Musumeci (trapexit) is a
listed project author and was missing from the credits; he is now credited in
`THIRD_PARTY_NOTICES.md`.

Remaining administrative step: a LICENSE file and `license` fields can only be
added after the Owner's decision.

## 14. Round 8 audit (measured)

### 14.1 Comparison tooling

No ScanCode, REUSE, Tree-sitter, PMD CPD or jscpd is installed in this
environment. A minimal local token-ngram comparator was written for this audit
(`scripts/code-similarity.py`): comments and strings are removed, identifiers
are lowercased (`raw` mode) or replaced by `ID`/`NUM` with keywords kept
(`structure` mode), and containment of the candidate's 8-gram (structure) and
10-gram (raw) sets in each reference file is measured. This is a screening tool
for human review, not a proof of copying or independence.

### 14.2 Measured coverage

| Metric | Value |
|---|---|
| Reference C files | 23 (`opera-libretro/libopera/*.c`) |
| Candidate Rust files compared | 27 of 27 (100% of `crates/**/*.rs`) |
| Candidate physical lines compared | 10,103 |
| Structural containment >= 0.30 (flagged) | 1 file |
| Raw containment >= 0.30 | 0 files |
| Highest raw containment | 0.019 (`cdrom.rs` vs `opera_bios.c`) |
| Highest structural containment | 0.600 (`replay3do-cpu/src/lib.rs` vs `opera_arm.c`, manually dismissed: a 12-line module/re-export file; raw score 0.000, the match is generic declaration structure) |
| Main CPU implementation (`arm.rs`) | 0.020 structure, 0.000 raw vs `opera_arm.c` |
| Main CD-ROM implementation (`cdrom.rs`) | 0.028 structure, 0.019 raw |
| MADAM (`madam/lib.rs`) | 0.024 structure, 0.003 raw |

Full per-file results: `docs/code-similarity.json`.

Limitations: 5DO is distributed as a binary (no C# source compared); 4DO's
mirror exists but was only used for license inspection; the comparator cannot
detect reordered or renamed translations that change n-grams heavily, so the
low scores are supporting evidence, not proof.

### 14.3 4DO license

`https://github.com/hayate891/fourdo` was cloned as a mirror of 4DO. It has no
LICENSE file; the `FreeDOCore` sources carry the FreeDO header (`www.freedo.org`).
The official 4DO license text is therefore **not verified**:
`PENDING_PROVENANCE` / `LEGAL_REVIEW_REQUIRED`. 4DO source was not used in
RePlay3DO.

### 14.4 license-analyzer-rs

`https://github.com/mao2009/license-analyzer-rs` was cloned at `1924118`. It
contains only a LICENSE file (MIT) and no implementation, so it is **not
usable** and was not used. Required capabilities recorded for it: cross-language
similarity, provenance ledger, constant provenance, development-process audit,
additional license terms, external vs bundled ROM distinction, missing
dependency license texts, artifact audit, audit coverage, and separation of
legal from technical judgement.

### 14.5 MIT verdict

Unchanged: **`MIT_ADOPTION_PENDING_LEGAL_REVIEW`**. The measured similarity
results support technical independence (no high raw similarity, one structural
false positive), but they do not resolve the FreeDO/Opera knowledge-clause
question, which is legal.

## 15. Round 10 audit (measured, comparator v2)

§14 is the historical round-8 record with the v1 comparator; the committed
`docs/code-similarity.json` is regenerated with the v2 tool and supersedes its
table. The v2 comparator (`matcher: token-window-v2`) adds local sliding-window
matching with match positions, function/block attribution, a number-preserving
mode, cross-language canonicalization (C/C++/C#/Rust), configurable reference
and target paths, reproducibility metadata (audit HEAD, reference SHA, per-file
SHA-256, settings, matcher id) and a self-authored fixture suite.

| Metric | Value |
|---|---|
| Reference | `opera-libretro/libopera` @ `ad9d717a`, 61 files (C and headers) |
| Candidate Rust files compared | 27 of 27 |
| Matcher / window | `token-window-v2`, window 12, structure mode |
| Whole-file containment >= 0.30 (and >= 128 tokens) | 0 files |
| Highest local coverage | 0.649 (`replay3do-cpu/src/lib.rs`, 12 lines, 57 tokens) |
| Next highest local coverage | 0.016 (`replay3do-libretro/src/lib.rs`) |
| `arm.rs` local coverage | 0.002 |
| Distinctive constants shared with reference | 103 (mostly hardware register offsets) |
| Numeric table matches | 1 |
| Fixture suite | 8 cases: 6 detected as expected, 0 false positives, 0 false negatives |

Manual confirmation of the 0.649 flag: `crates/replay3do-cpu/src/lib.rs` is a
module declaration plus a `pub use` list; in structure mode a long identifier
list normalizes to `ID, ID, ...` and matches a similar token run in
`opera_arm.c`. It is a normalization false positive, not translated logic.

Unavailable references: `/home/loach/opt/5do` (binary distribution, no source),
4DO source mirror (not present). Not compared, not assumed independent.

The v2 scan still cannot detect reordered or heavily rewritten logic; low
scores remain supporting evidence, not proof. The DSP shifter/ALU and CLIO
CSTAT items in §13.3 stay `PROVENANCE_REVIEW_REQUIRED`.

## 16. Round 11 targeted provenance checks

Audit HEAD `87b7673`. Comparator v2 (§15) was re-run on single subsystem/file
pairs in `structure` and `numbers` mode. These are screening measurements: low
similarity supports independence but does **not** prove it, and none of the
results below clears a semantic-level suspicion.

| Item | Reference | v2 result | Outcome |
|---|---|---|---|
| DSP shifter/ALU | `opera_dsp.c`, `opera_dsp2_i.h` | whole-file 0.004; longest local run 13 tokens; 14 shared constants | not cleared |
| CLIO CSTAT | `opera_clio.c/.h` | 0.005; longest run 13 tokens; 27 shared constants | not cleared |
| ROM fetch 17 | `opera_arm.c`, `opera_mem.c` | 0.003; longest run 13 tokens; 15 shared constants | not detected |
| CD fixed responses | `opera_cdrom.c`, `opera_xbus_cdrom_plugin.c` | 0.003; longest run 12 tokens | not verified |
| READ_ID (`0x83`) | same | no match | behavioural gap |
| Newest code since the round-8 audit (`ac5628d..87b7673`, rounds 9-10 in the repo's numbering; 8 files) | all of `libopera` | 0 whole-file flags; 1 table match; longest local run 22 tokens (multi-argument call) | no new high-similarity signal |

### 16.1 Items that stay open

**DSP shifter.** `SHIFT_TABLE` assigns every reference `case` label to the same
operation, keeps the reference pairing (`7/23` CLIP, `8/24` feedback), uses the
same saturation values (`0x7FFF_F000`, `0x8000_0000`) and reproduces the
feedback expression `((Y << 1) & 0xFFFE0000) | (carry ? 1 << 16 : 0) | (Y & 0xF000)`.
That is reference-derived expression, not independently derived behaviour;
only the Rust enum abstraction and the selector plumbing are new.
`PROVENANCE_REVIEW_REQUIRED`.

**CLIO CSTAT.** The `0x28` write handler follows the reference statement order
and mask composition (`value & ~(reset | clear-on-zero | watchdog)`, then
`old & watchdog`, then `old & value & clear-on-zero`, then the DIPIR reset
latch). The individual bit values are hardware register definitions; the
composition is reference-observed. `PROVENANCE_REVIEW_REQUIRED`.

**ROM fetch cost.** `ROM_FETCH_CYCLES = 17` comes from the reference
`ROM_SCYCLE (35 * OPERA_ARM_CYCLE_ONE / 2)`. The reference cites the 3DO
hardware specification and the ARM60 datasheet for the 35-tick figure, so it is
not merely a reference invention, but that figure was not independently
verified here. The `/2` is the documented ARM-half-of-25 MHz ratio; rounding
`17.5` down to `17` is RePlay3DO's choice. V2 `numbers` mode does not flag it:
the tool reports numeric tables and distinctive constants >= 256, not a single
derived timing constant.

**CD fixed responses.** The response bytes for `0x82`, `0x8B`, `0x8C` and
`0x8D` are not present in the available reference source, and this repository
holds no independent evidence for them. They are reference-observed
behavioural data. **Partially superseded at `2fc6711` (§16.10):** `0x8B` and
`0x8C` are now derived from the inserted disc's TOC; `0x82`, `0x83` and
`0x8D` remain observed data.

**READ_ID.** ~~The reference implements `0x83` from an explicit persona
(manufacturer `0x0010`, device `0x0001`, ...). RePlay3DO deliberately does not
adopt those persona values and leaves the command unsupported. That is a
compatibility gap and an independent choice, not a copying finding, and it is
not evidence of independence either.~~
**Superseded at HEAD `a93a109` (§16.6):** RePlay3DO now implements `0x83`
(`READ_ID_RESPONSE`, `crates/replay3do-core/src/cdrom.rs:118`, handler at
`:767`) and returns the reference-observed persona (`0x0010` MEI /
`0x0001` CD-ROM), including the XBUS-controller variant. That is a
compatibility change, not a provenance clearance: the persona bytes remain
observed-reference-derived behavioural data, and they are not evidence of
independence.

The round-10 replacement of the `0xBADACCE5` sentinel closed a provenance item
only. It is not hardware-confirmed and does not resolve the legal question;
`PROVENANCE_REVIEW_REQUIRED` remains.

### 16.2 5DO and 4DO

| Project | Local availability | Recorded license information | Comparison |
|---|---|---|---|
| 5DO | `/home/loach/opt/5do`, binary bundle v1.27.0 (`c25fab8`) | `LICENSE`: FreeDO modified LGPL with the verbatim FreeDO notice; `THIRD-PARTY-NOTICES.md` and `docs/Licensing.md`: 4DO game database GPL-2.0, Opera inherits the same modified LGPL, donationware non-commercial, no written rights-holder permission and no clean-room replacement | No C# source in the bundle: code **uncompared**, not assumed independent |
| 4DO | not present locally (no checkout under `~/src`) | Public source is cited as `github.com/4do/4do`; per 5DO's notices the project is GPL-2.0 with a FreeDO modified-LGPL core. The official text is not verified locally | **Uncompared**, not assumed independent |

### 16.3 Newly derived vs reference-observed

| Item | New in RePlay3DO | Reference-observed |
|---|---|---|
| DSP shifter | enum typing, selector plumbing, out-of-range no-op | case-to-operation assignment, CLIP constants, feedback bit composition |
| DSP ALU | operand-request model, flag helpers | case grouping/order (manual review, not measured) |
| CLIO CSTAT | register-window model, event return | mask composition and statement order |
| ROM fetch | rounding of 17.5 to 17, overlay condition | 35-tick ROM figure and `/2` clock ratio |
| CD responses | packet/FIFO state machine, response bookkeeping | the fixed response bytes |
| MADAM line table | the array type annotation | the 8 values of `PIXELS_PER_LINE_MODULO` (identical to `opera_vdlp.c`) |

### 16.4 license-analyzer-rs

`/home/loach/src/license-analyzer-rs` at `1924118` still contains only
`LICENSE` (MIT) and `.gitignore`. It has no implementation and is **not
usable**, so it was not used. No Issue was opened and nothing was posted.

### 16.5 Remaining technical blockers (as recorded in round 11)

* DSP shifter/ALU and CLIO CSTAT composition: independent re-derivation from
  hardware documentation, or a documented clean-room note, is still missing.
* ROM wait states: no in-repo hardware measurement.
* CD fixed response bytes and READ_ID persona: no hardware evidence.
* 5DO/4DO code could not be compared (no local 5DO source, no 4DO checkout).
* Comparator v2 cannot detect reordered or rewritten logic; semantic review
  remains manual.

## 16.6 Round 14 re-verification (HEAD `a93a109`)

Round 14 re-checked the open provenance items against the code rather than
against earlier notes. Facts below are **verified at HEAD `a93a109`**; the
earlier round records are kept unchanged above. This is the single
consolidated provenance ledger; no separate document is created.

Stale references corrected: §13.3 and §15 use pre-rename paths such as
`cpu/src/lib.rs`; the current paths are `crates/replay3do-*/src/`. Line
numbers in earlier sections are historical and are not renumbered here.

| Provenance item | Current location at `a93a109` | Verified state |
|---|---|---|
| DSP shifter map, ALU grouping, CLIP constants, feedback layout | `crates/replay3do-dsp/src/lib.rs`; `SHIFT_TABLE` at 622-655, `CLIP_POSITIVE` at 583, `CLIP_NEGATIVE` at 586 | Still `PROVENANCE_REVIEW_REQUIRED`; the code documents the assignment as observed from reference behaviour |
| CLIO CSTAT composition | `crates/replay3do-clio/src/lib.rs:318-338` | Still `PROVENANCE_REVIEW_REQUIRED`; mask composition and statement order remain reference-observed |
| ROM fetch cost | `crates/replay3do-core/src/bus.rs:62` (`ROM_FETCH_CYCLES = 17`) | Still provisional: reference `35/2` rounded down; no in-repo hardware measurement |
| MADAM line table | `crates/replay3do-madam/src/lib.rs:306` (`PIXELS_PER_LINE_MODULO`) | Table values match the reference; the array type annotation is the only new expression |
| CD fixed responses | `crates/replay3do-core/src/cdrom.rs` (`0x82`, `0x8B`, `0x8C`, `0x8D`) | At `a93a109`: observed-reference behavioural data. `0x8B`/`0x8C` are superseded by §16.10; `0x82`, `0x83` and `0x8D` remain observed |
| READ_ID persona (`0x83`) | `crates/replay3do-core/src/cdrom.rs:118`, handler `:767`, XBUS variant `:142` | Implemented now; §16.1's "leaves unsupported" text is superseded. Still not a provenance clearance |
| AI-assisted provenance limitation | §3, §9 | Unchanged: origin is this project under supervision; model-training provenance cannot be proven |

### 16.6.1 License and dependency state

* **No LICENSE file exists and none of the 11 crates has a `license` field**
  (verified: `crates/*/Cargo.toml`). This is an Owner decision (LA-01); this
  audit does not add one.
* The dependency inventory (154 third-party packages) shows no dependency
  incompatible with MIT distribution. The closest case is `r-efi`
  (`MIT OR Apache-2.0 OR LGPL-2.1-or-later`, MIT elected). Apache-2.0-only
  crates (`lzma-rust2`, `rusty_flac`, `zopfli`) are allowed by their own
  permissive terms.
* Supply chain, not license: `bincode 1.3.3` (`RUSTSEC-2025-0141`) and
  `zip 2.6.1` (via `zmd-core`) advisories remain engineering follow-up items
  (LA-03/LA-04).

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.** MIT legal
eligibility is not resolved by this round.

## 16.7 Round 15 re-verification and remediation

Round 15 works from `c4c1e2b` (round-14 end `5d26942` plus the ZMD and PC-trace
fixes) on branch `mao2009/bullhead-r15`. Facts below were measured in this
round; the earlier sections are kept unchanged.

### 16.7.1 Dependency and advisory state (measured)

| Item | Before | After | Evidence |
|---|---|---|---|
| `zmd-core` | 0.1.0 | 0.2.0 (crates.io, MIT, MSRV 1.88) | `Cargo.lock`; `cargo tree -p zmd-core` |
| `zip` (via zmd-core) | 2.6.1 | 9.7.3 | `cargo tree -i zip` |
| `RUSTSEC-2026-0548` (zip stream/local-header mismatch) | applicable | no longer in the tree (`zip 9.7.3` is outside the affected range) | `cargo deny check advisories` |
| Save-state codec | `bincode` 1.3.3 | `postcard` 1.2.0 (MIT OR Apache-2.0) | `crates/replay3do-core/src/savestate.rs` |
| `RUSTSEC-2025-0141` (bincode unmaintained) | applicable | no longer in the tree | `cargo tree -i bincode` fails; `cargo deny check advisories` |

`STATE_VERSION` is now 4 because the save-state payload encoding changed.
`cargo deny check` at this round reports `advisories ok, bans ok, sources ok`;
`licenses` still fails only for the eleven first-party crates that have no
`license` field, which is the Owner decision LA-01, not a third-party license
conflict. The ZMD MODE1/2048 cooked-sector offset remains covered by a unit
test against `zmd-core` 0.2.0, and a new two-media test covers archive disc
selection.

### 16.7.2 Re-derivation work (measured)

These changes reduce reference-derived *expression*; they are not a legal
clean-room claim and do not by themselves change the verdict.

| Item | Change | What remains observed / interoperability data |
|---|---|---|
| DSP shifter | Selector decoded by rule (low nibble selects the op, bit 4 only changes right-shift fill) instead of a case-for-case table | Numeric shift amounts per selector position |
| DSP CLIP | Saturation direction derived from two's-complement overflow; `CLIP_POSITIVE` built from `i16::MAX` plus a documented guard | Guard nibble `0xF000` |
| DSP feedback | Composed from high-bit mask, sign relocation and guard nibble | Bit-16 / guard-nibble layout |
| DSP ALU | Codes decoded into an `AluOp` with shared add/sub flag helpers | Code-to-operation assignment, MUX selection, operand order |
| CLIO CSTAT | Fields applied one rule at a time (write-0-to-clear status, hardware-owned watchdog, command bits, DIPIR latch) instead of one mask expression | The field rules themselves (observed register behaviour) |
| MADAM line-width table | Re-derived from the modulo display geometry | Values that the derivation does not determine |

The DSP and CLIO changes are behaviour-preserving against the existing tests
(363 workspace tests pass; the CLIO change was additionally checked against the
old expression for all 65,536 old/written byte pairs).

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.** Legal eligibility
is not resolved by this round; the remaining technical items are the DSP
tag/MUX/multiplier encodings, the CLIP guard and feedback layout, the ROM wait
figure, the CD fixed response bytes, the READ_ID persona and the MADAM table
entries that could not be derived.

## 16.8 Round 16: license-analyzer-rs v0.1.0 integration (measured)

The previous rounds recorded that `license-analyzer-rs` was not usable
(§14.4, §16.4). In round 16 the upstream repository now has a v0.1.0
implementation, so it is integrated as a development/CI tool.

| Item | Value |
|---|---|
| Tool | `license-analyzer` (crate `license-cli`) |
| Version | 0.1.0, reported as `tool_version` in every JSON report |
| Source | `https://github.com/mao2009/license-analyzer-rs`, `origin/main` |
| Commit | `df9dc1b` ("v0.1.0: ライセンス解析基盤の初期実装") |
| Release tag | none published; the commit is the v0.1.0 state |
| Local checkout before | `1924118` (Initial commit, no analyzer code) |
| Rust toolchain | 1.100.1 (the tool declares MSRV 1.95) |
| Runner | `scripts/license-analyze.sh` |

Commands (project root, JSON to a scratch directory):

```text
license-analyzer --path . scan --format json
license-analyzer --path . dependencies --format json
```

`check`, `report` and `provenance` were **not** run: they require a
`license.contract.toml`/`provenance.toml`, and a contract declares the target
project license, which is an Owner decision (LA-01). A missing contract is not
a pass; the tool correctly reports it as `LIC060` CRITICAL.

### 16.8.1 Results (measured at `9fb7d9c` plus round-16 work)

`scan`: status COMPLETE, 3 diagnostics:

| ID | Severity | Finding |
|---|---|---|
| LIC010 | MAJOR | "Unknown license text" for `scripts/license-analyze.sh` - a false-positive candidate: the script is license-analysis tooling that mentions license names, not a license grant, and it carries no license text |
| LIC012 | MINOR | No project license declaration in the root manifest (Owner decision) |
| LIC016 | INFO | 51 of 51 source files have no SPDX header (optional under the project license) |

`dependencies`: status COMPLETE, 169 packages. The tool's category counts
are 11 workspace members, 19 direct, 146 transitive and 11 path; the
categories overlap, so they do not sum to the package total. 20 diagnostics,
7 MAJOR / MERGE_BLOCKER.

| ID | Count | Meaning |
|---|---|---|
| LIC024 | 11 | Workspace crate declares neither `license` nor `license-file` (7 MAJOR, 4 MEDIUM): the same LA-01 Owner decision, **not** a third-party incompatibility |
| LIC023 | 9 | Duplicate crate versions resolved (INFO, OPTIONAL; e.g. `bitflags` 1.3.2/2.13.2) |

No third-party dependency was reported with an unknown or disallowed
license. The previous dependency inventory (§16.7.1) therefore stands: no
third-party license is incompatible with MIT distribution.

### 16.8.2 Comparison with the previous analysis

There is no earlier machine-readable analyzer result to diff: the tool did not
exist in a usable form. Compared with the hand-maintained audit, the new
detections are the two project-level facts above (no license declaration, no
SPDX headers) and the duplicate-version inventory; nothing previously classified
as resolved re-appeared. No finding was reclassified as a false positive:
LIC024 on the first-party crates is accurate, it just reflects the pending
Owner decision.

### 16.8.3 Feedback to license-analyzer-rs

* `scan` reports LIC010 "Unknown license text" for a shell script that
  merely mentions license names (the analyzer's own runner). A detector that
  only fires on an actual license-text block, or that reports the matched
  fragment, would make this a non-finding. Not filed separately (minor).
* `provenance --format json` with no ledger present reports
  `provenance ledger path escapes the analysis root: provenance.toml`
  (LIC041 MAJOR). The path does not escape the root; the ledger is simply
  missing. A "missing ledger" message would be accurate and would not suggest a
  traversal. Filed upstream as
  https://github.com/mao2009/license-analyzer-rs/issues/4 (root cause:
  `load_ledger` maps every `PathError` to `ProvenanceError::Escape`).

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.** The analyzer adds
evidence, not a license decision.

## 16.9 Round 17: pinned analyzer, quality gate and baseline

| Item | Value |
|---|---|
| Released tool | `license-analyzer` v0.1.0, commit `df9dc1bf510349d46a1d29ec596c6a9ec7075fa3` |
| Development build used | `403e9e0` (Draft PR `mao2009/license-analyzer-rs#6`; unreleased) |
| Binary | `--version` prints version, commit, dirty flag and profile; the runner also prints the binary SHA-256 |
| Report schema | `schema_version` 1, validated by `scripts/license_gate.py` |
| Runner | `scripts/license-analyze.sh [--mode report\|gate\|baseline\|diff]` |
| Baseline | `docs/license-analysis/baseline.json` (recorded findings, approvals `pending`) |

The JSON is parsed, not grepped: the gate checks required fields, the pinned
`tool_version`, the schema version, `status == COMPLETE` for v0.1.0, and that
`summary` counts agree with the diagnostics list.

Round-17 result at `mao2009/bullhead-r17` with the development build:

| Metric | Value |
|---|---|
| Findings | 22 (LIC012 x1, LIC016 x1, LIC023 x9, LIC024 x11) |
| Blocking | 7, all LIC024 MAJOR: first-party crates with no `license` field |
| Third-party license violations | 0 |
| `gate` | FAILED (7 unapproved blockers) - correct while the Owner decision is open |
| `diff` vs baseline | 0 added, 0 resolved |
| LIC010 on the analyzer runner | No longer reported (fixed upstream as a general file-kind rule, not an exclusion) |

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.** Recording a
finding in the baseline is not an exemption; only an Owner approval clears a
blocker in `gate` mode.

## 16.10 Round 19: independent re-derivation of the CD disc-info and TOC responses

Round 19 starts from `5ad981a` on `mao2009/r19-c-provenance`. Unlike rounds
16-18, this round replaces product code. It is a technical provenance result,
not a legal decision.

### 16.10.1 Provenance ledger entries

| Field | `0x8B` READ_DISC_INFO | `0x8C` READ_TOC |
|---|---|---|
| Target file / function | `crates/replay3do-core/src/cdrom.rs`, `Cdrom::execute_packet`, arm `0x8B` | same, arm `0x8C` |
| Old implementation origin | Fixed byte array captured from observed drive behaviour in round 6; no specification in this repository | same |
| Suspicion | The payload was a constant `[0,1,1,0x47,0x0C,0x34]`; `0x47:0x0C:0x34` is exactly the absolute MSF of Psychic Detective Disc 1's physical lead-out, so it was disc-specific data, not a drive property | The payload was the constant track-1 TOC entry; it described one disc's geometry |
| New specification basis | CD absolute addressing: LBA 0 is the first sector after the two-second (150-frame) lead-in, so absolute frame = LBA + 150. MSF is that absolute frame count in binary (not BCD). The drive's `disc_data` holds `msf_total` = lead-out in absolute MSF, `msf_current` = current sector in absolute MSF, and the first/last track numbers | The same `disc_data` holds the TOC entry array; entry 1 is `res0, CDCTL, track, res1, MSF, res2`, with `CDCTL = 0x14` for a data track (ADR 1 plus the data-track bit) and the track start in absolute MSF |
| Evidence | Runtime save states written by the reference core (`~/opera-verify/**/*.state`, measured in this round): Psychic Detective Disc 1 `msf_total = 71:12:52` -> lead-out LBA 320302; Disc 2 `68:22:02` -> 307502; Disc 3 `70:38:42` -> 317742; another disc `59:15:65` -> 266540. In every state `msf_current = current_sector + 150`, which fixes the absolute-MSF convention. Disc 1's `0x8B` value is exactly the old constant, which confirms the old constant's meaning | The track-1 entry in the same states is `[0,0x14,1,0,0,2,0,0]`, i.e. start MSF 00:02:00 = LBA 0 + 150, exactly the old `0x8C` payload |
| New implementation | `lba_to_msf` (inverse of `msf_to_lba`, saturating at 99:59:74) and the `0x8B` arm built from `MediaManager`'s TOC: `[0x8B, disc_id, first_track, last_track, total MSF, status]` | The `0x8C` arm built from the first TOC entry: `[0x8C, 0, CDCTL, track, 0, start MSF, 0, status]` |
| Reference material | No external document was needed. CD MSF/LBA addressing and the Q-subchannel control/ADR byte are standard CD conventions (ECMA-130 / MMC); the media TOC is the repository's own `replay3do_media::DiscToc` | same |
| Specification investigation | This session's agent, from the reference save states (SubQ Savant 1.4 Free, `opencode-go/subq-savant-1.4-free`) | same |
| Implementation | Same agent and session | same |
| Independence limit | The specification evidence comes from the reference core's saved runtime data, not from hardware documentation, and the same agent did both the investigation and the implementation. This is not a certified clean-room implementation. The measurements are reproducible by parsing the state files (chunk `XBUS`, CD-ROM payload `CDRM` v2) | same |
| Tests | `disc_info_follows_the_inserted_media_geometry` (two image sizes give different MSF), `toc_response_is_the_requested_track_entry` (track 1 and an invalid track; extended to track 2/3/0xAA in round 20), `absolute_msf_matches_the_confirmed_disc_geometry` (the three confirmed lead-outs, round trip with `msf_to_lba`, saturation), `disc_info_and_toc_without_a_disc_report_no_geometry`. The identification test now expects the derived 20-sector value. `cargo test --workspace`: 388 passed, 0 failed at `9e5a573` | same run |
| Remaining legal / technical issues | The disc-id byte is still 0 (no source in the TOC); `0x8D`, `0x83` and `0x82` payloads remain observed data; no real disc image is present on this host in this session, so a boot-level regression could not be measured. The 5DO difference of about 300 sectors is still unexplained: the physical TOC lead-out for Disc 1 is confirmed as 320302, but 5DO's value could not be reproduced here | same |

### 16.10.2 Result

* Newly resolved provenance items: **2** (`0x8B`, `0x8C` fixed payloads
  replaced by TOC-derived values).
* The `0x8B` constant was not copied logic in the usual sense, but it was
  disc-specific observed data embedded in the drive model; it now follows the
  inserted media.
* No license verdict changes. `0x8D`, `0x83`, `0x82`, the READ_ID persona, the
  DSP encodings, the ROM wait figure and the MADAM width table remain
  `PROVENANCE_REVIEW_REQUIRED` or interoperability data.

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.**

## 16.11 Round 20: multi-track TOC, the 5DO sector difference, and the boot blocker

Round 20 starts from `9e5a573` (round 19 C, PR #6) on
`mao2009/r20-supervisor`. It records measured results, not a legal decision.
Earlier sections are kept unchanged; this section is the current state.

### 16.11.1 `0x8C` READ_TOC: request semantics and multi-track evidence

The `0x8C` response is not always the first TOC entry. The request packet
carries a track selector in byte 2 (`[0x8C, 0, track, 0, 0, 0, 0]`):

* an existing track number returns that track's entry,
* `0xAA` returns the lead-out entry,
* anything else (including 0, a gap in track numbering, or a track beyond the
  last) is a tagged error with no entry.

Evidence: the reference implements `cdrom_cmd_read_toc` and reads
`cmd[2]`; its entry is `res0, CDCTL, track, res1, MSF, res2`, `CDCTL` is
`0x14` for data and `0x10` for audio, and MSF is absolute (LBA + 150). This was
also observed directly from 5DO with a synthetic two-track CUE built around the
unchanged Disc 1 data: `[0x8C,0,1,...]` answered
`8C 00 14 01 00 00 02 00 00 E3` and `[0x8C,0,2,...]` answered
`8C 00 10 02 00 47 0C 34 00 E3` (track 2 starts at LBA 320302, absolute
71:12:52). RePlay3DO now implements this, including the `0xAA` lead-out path
and the two-byte error response.

### 16.11.2 The 5DO difference of about 300 sectors: explained, not applied

The difference is between two legitimate disc sizes, not an emulation error:

| Source | Value | Meaning |
|---|---|---|
| 5DO `info` for Disc 1 | `sectorCount` 320302, `volumeBlockCount` 320000 | physical TOC lead-out vs ISO9660 PVD volume size |
| 5DO `0x8B` reply | `47 08 32` (absolute frames 320150 = 320000 + 150) | uses the ISO volume size |
| Reference `disc_data` (Opera save states) | `71:12:52` (320452 = 320302 + 150) | uses the TOC lead-out |

RePlay3DO uses the TOC lead-out, like the reference's `disc_data`. The 300
sectors are the part of the disc outside the ISO volume. No value is
subtracted blindly; which figure real drive hardware reports is still
unconfirmed, and both are recorded.

### 16.11.3 READ sector count: reference 24-bit field, product one byte

The reference reads the READ count as `cmd[4]<<16 | cmd[5]<<8 | cmd[6]`, and
the OS sends packets such as `[0x10,0,2,0,1,0,0]` (0x010000). RePlay3DO uses
the low byte (zero = one sector). Adopting the 24-bit field was tried in this
round and **regressed the Boot ROM**: with an unpaced data path the BIOS
over-read the huge transfer and failed at the label read (`0x96`), before the
OS loaded. It was reverted. Matching the reference needs paced CD sector
delivery (the reference schedules sectors by drive speed), which is an open
implementation item. The current one-byte behaviour is what the boot path was
verified with, and the divergence is recorded rather than hidden.

### 16.11.4 CLIO `0x308` read mirror

`0x308` (DMA clear) reads back as `0x304` (DMA enable) in the reference
(`opera_clio_peek`). RePlay3DO now mirrors it and a unit test covers the
readback and the clear-on-write behaviour. This is a hardware-compatibility
fact from the reference, not an independent measurement.

### 16.11.5 Operator folio startup: reproduced, not yet resolved

With oss-3do-bios (`22a16ce7...`) and Psychic Detective Disc 1, RePlay3DO still
prints `oper: couldn't open 'Operamath' folio, err -784527340` and the same
for graphics/audio, then `no shell task`. 5DO with the same inputs starts
operamath, graphics, audio and eventbroker and reaches the shell.

Measured in this round (not a fix): at frame 600 both emulators are at
Operator PC `0x285AC` in User mode, but 5DO has executed 16,417 SWIs and
RePlay3DO 158. 5DO's module registry list at `0x364F0` is populated; the
RePlay3DO one is empty. The operamath module is loaded at `0x40F00`, but the
kernel never reads its header (a read watchpoint saw no access), so the
relocation/entry patch seen in 5DO never happens. The error literal
`0xD13D1014` is returned by an Operator dispatcher at `0x32384` when a type
field is 0.

The module load request is SWI `0x10025` at FileSystem PC `0x3FA24`; its
handler (SWI vector `0x08` -> `0x18468` -> dispatch) is `0x1BD1C`. The SWI
**never returns** to `0x3FA28`: the 0x2C18 bytes requested are already in RAM
at `0x40F00` (written by kernel PC `0x148A0`), so the caller is blocked in a
kernel wait, not on missing data. The machine then idles at Operator
`0x284E8`. This is the narrowest confirmed failure point so far.

Independent agents reviewed the ARM exception paths (no defect found) and the
CLIO interrupt/timing model (the reference raises INT0 bit 11, AudioFIQ, which
RePlay3DO does not; a naive AudioFIQ injection flooded the FIQ line and was
rejected). A CPU-timing experiment (adding ~3 cycles per instruction) also
broke early BIOS boot and was rejected. The root cause is still open.

### 16.11.6 Provenance states

| Item | State |
|---|---|
| `0x8B`/`0x8C` fixed payloads | `FIXED_PAYLOAD_REMOVED`, `BEHAVIORAL_EVIDENCE_AVAILABLE`; `INDEPENDENT_SPEC_PENDING` (drive hardware), `LEGAL_REVIEW_PENDING` |
| `0x8C` track selection / `0xAA` / error path | `BEHAVIORAL_EVIDENCE_AVAILABLE` (reference code + 5DO transcript), `INDEPENDENT_SPEC_PENDING` |
| 5DO ~300-sector difference | origin measured and explained; hardware choice unresolved |
| READ 24-bit count | reference-observed; adoption blocked by unpaced data path |
| `0x82`, `0x83`, `0x8D`, `0x85`, READ_ID persona | unchanged observed data, `LEGAL_REVIEW_PENDING` |
| CLIO `0x308` mirror | reference-observed hardware behaviour, implemented |

### 16.11.7 Round summary

* Agents: 2 investigations launched in parallel (maximum 2 concurrent); 1
  failed at launch because its configured model was deprecated, 1 completed;
  a second delegate for the failed task completed. Results were reviewed by
  the Supervisor. No agent result is reported that did not run.
* Newly resolved review items: R19C-01 (track selector), R19C-02 (multi-track
  tests), R19C-03 (MSF boundary tests and documented saturation), R19C-05
  (disc-change geometry test), R19C-06 (tray/disc state test), R19C-07..09
  (documentation). R19C-04 is recorded as the state table above.
* Newly explained: the 5DO ~300-sector difference.
* Not resolved: the Operator folio startup failure, the READ 24-bit count,
  AudioFIQ, and the remaining fixed responses.
* Independent review of `fd59b99`: 0 MERGE_BLOCKER, 1 MEDIUM (missing test
  for the READ MSF field rejection) and 3 MINOR/OPTIONAL notes. The MSF
  rejection test was added, the unreachable zero-count branch was removed and
  the `0xAA` lead-out path no longer fabricates an entry for an empty TOC.
* Tests at this HEAD: `cargo test --workspace` 393 passed, 0 failed.
* `license-analyzer` 0.1.0 (binary sha256 `b6fb9f4c...`) at this HEAD: 24
  findings, 9 blocking. The blockers are the known Owner-decision items:
  LIC024 x11 (first-party crates without a `license` field), plus LIC010 x2
  on `scripts/license-analyze.sh` and `scripts/license_gate.py`
  (false-positive candidates: scripts that mention license names), LIC012 x1
  and LIC016 x1 (no project license declaration / no SPDX headers). LIC023 x9
  are duplicate crate versions. No third-party dependency has an unknown or
  disallowed license. A clean analyzer run is not a legal MIT guarantee.

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.** The technical
work does not decide the license, and Owner approval is still required for
MIT adoption, LICENSE, copyright changes, merge and release.

## 16.12 Round 19 D: hardened gate, pinned analyzer, resolved review findings

Round 19 processes the nine license-related review findings that stayed open
after round 18 (R17-CR01..07, LA17-CR01..02) and re-verifies Issue #4.

| Item | Value |
|---|---|
| Analyzer | `license-analyzer` 0.1.0, commit `06ed44747c86e5c891f710d885c72eee39271d54` (Draft PR `mao2009/license-analyzer-rs#6`) |
| Binary SHA-256 | `55284656008b03a5556ef0e5fd93867f0b826eab0c5e59b2f08a527c3162731a` (release profile, clean tree) |
| Report schema | 1; reports now carry an `analysis` identity and every diagnostic a content `fingerprint` |
| Baseline | `docs/license-analysis/baseline.json`, schema v2 with pinned run metadata; all approvals `pending` |
| Gate self-tests | `scripts/test_license_gate.py` (11 tests: strict JSON, duplicate keys, approval invalidation, stale metadata, legacy migration, missing contract) |

Measured with the pinned binary at `mao2009/r19-d-quality`:

| Metric | Value |
|---|---|
| Findings | 22 (LIC012 x1, LIC016 x1, LIC023 x9, LIC024 x11) |
| Blocking | 7, all LIC024 MAJOR on first-party crates without a license field |
| Third-party license violations | 0 |
| `gate` | FAILED: 7 unapproved LIC024 blockers + no contract check (8 failures) |
| `diff` vs baseline | 0 added, 0 resolved, 0 changed |
| `cargo deny check licenses` | FAILED on the same unlicensed first-party crates (not exempted) |

What changed in the evidence chain:

* The gate validates the report JSON strictly and rejects unknown
  severity/disposition as a format error.
* Reports are bound to their command kind, repository, source HEAD/prefix,
  configuration digest, tool build and session; mixing reports is rejected.
* The tool is pinned by full commit, binary SHA-256 and profile; a dirty build
  is rejected in gate mode.
* Approvals are bound to the finding fingerprint and all recorded content;
  changed findings lose the approval.
* The contract check runs when a contract exists, and its absence is a gate
  failure, not a pass.
* Upstream, build provenance is rebuilt on HEAD changes, license carriers are
  classified as documents (structured license documents included, explicit
  `license-file` honored), and ledger error classes are preserved.

Fuzzing: `savestate_decode` ran 220,549,487 executions in 901 s without a
crash (peak RSS 587 MB, 29 edges covered). Coverage is limited by the
magic/version header; corpus seeding is follow-up work.

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.** No blocker was
exempted, no license was changed, and no approval was granted.

## 16.13 Round 21: integrated validation and CD pacing

Branch `mao2009/r21-c-integrated-validation` from `8fd6bde`, merging the
quality (#8 `53c799b`), analysis (#9 `02b779f`), gameplay/Operator (#10
`276f0fe`) and round-20 C (#11 `8fd6bde`) lanes. This is a technical
integration record, not a legal decision.

| Item | State |
|---|---|
| CD `0x8C` track selection / `0xAA` / error | implemented; `BEHAVIORAL_EVIDENCE_AVAILABLE`, `INDEPENDENT_SPEC_PENDING` |
| CD sector pacing | implemented from the CD 75 sectors/s frame rate and the ARM clock; `BEHAVIORAL_EVIDENCE_AVAILABLE` (reference schedule model), timing not hardware-measured |
| AudioFIQ (INT0 bit 11) | implemented from the reference DSP INT-write semantics; one FIQ per request, no flooding. `BEHAVIORAL_EVIDENCE_AVAILABLE` |
| READ 24-bit count | `INDEPENDENT_SPEC_PENDING`: the reference reads 24 bits, but the Boot ROM deadlocks with a 65536-sector transfer while it polls POLL_RESPONSE. The one-byte interpretation is retained and documented, not claimed correct |
| Operamath module entry | runs at `0x36500`/`0x38230` (frame 337); folio registration / SWI `0x10025` completion still fails |
| 5DO ~300-sector difference | origin explained (ISO volume 320000 vs TOC lead-out 320302); hardware choice unresolved |
| `0x82`, `0x83`, `0x8D`, `0x85`, READ_ID persona, DSP encodings, ROM wait, MADAM width table | unchanged, `LEGAL_REVIEW_PENDING` / `PROVENANCE_REVIEW_REQUIRED` |

The Operamath folio files exist on the disc
(`$boot/System/Folios/OPERAMATH.PRIVFOLIO` and the graphics/audio equivalents),
so the failure is not missing media. The error literal `0xD13D1014` is
kernel-family data returned through the folio path; replacing it with success
was explicitly not done.

Tests on the integration branch: `cargo test --workspace` 501 passed, 0
failed; `cargo fmt --all --check`, `cargo check --workspace --all-targets`,
clippy (0 errors) and the release workspace build pass. Real-ROM 10-minute
gameplay is not verified.

**Verdict: unchanged - `MIT_ADOPTION_PENDING_LEGAL_REVIEW`.**
