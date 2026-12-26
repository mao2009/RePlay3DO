# Phase 2 Round 23 — Supervisor ledger (Development First / Boot Breakthrough attempt)

Base: `64f1ca004fdd00e7c2c160765147f486262b6258` (`phase2/r22-integration`)
Integration branch: `phase2/r23-integration` (worktree `/tmp/r23-integ`)

## Start-state verification (measured, not carried over)

- `origin/main` = `e8301671ed4f2ba6600f2410e117a2975a9b41cb`
- `origin/phase2/r22-integration` = `64f1ca0...` (matches specified HEAD)
- PR #19: OPEN but HEAD is `533065e...` on `phase2/r3-supervisor` (**differs** from the
  R22-integration branch; PR was not updated this round). Its CI rollup at start:
  `check` SUCCESS, `libretro` SUCCESS, `android-libretro` SUCCESS,
  `licenses` FAILURE (known owner-held; not touched).
- Supervisor runtime: specified `gpt-6-luna` was **not** the executing model in this
  session; actual = `muse-ember-1.1` via `opencode-go` (PI_MODEL). Recorded as a diff.
- A prior Worker-B commit (`5e38319`, branch `phase2/r23-b-hw`) already existed at round
  start; it was treated as untrusted input and independently re-verified (below), not adopted blindly.
- Opera reference: `dev/replay3do-trace` @ `a2a5859151a40d94bca7103a021a7812c49b7c68`
  present locally; worktree verified clean after every instrumentation pass.
- BIOS (sha256 prefixes, 1048576 B): pinned `22a16ce7...`, fixed `1f296771...`, Opera Boot ROMs also present locally.
- Media: anonymized IDs only (`MEDIA-B-D1`); no real names/paths in repo artifacts.

## Worker B (CR22-01..05) — integrated commit `5e38319` + supervisor `c204a9b`

Supervisor-verified in the B worktree before integration:

- `cargo test -p replay3do-core --lib nvram` => 18 passed
- `cargo test -p replay3do-core --lib xbus` => 22 passed

Verdicts:

- CR22-01 (MAJOR): **resolved**. Auto-format only for missing / empty /
  regular-size-all-zero images; content-bearing (partial-header, short,
  oversized, structurally dubious) images are preserved byte-for-byte in the
  first 32 KiB read. Guest-write + save path covered by
  `preserved_nvram_content_survives_guest_write_and_save_via_bus`.
  Residual: oversized files are still truncated to 32 KiB on read (pre-existing);
  trailing bytes beyond 32 KiB are not part of the device image.
- CR22-02 (MEDIUM): **resolved (minimal)**. `is_initialized()` documented as
  DiscLabel identification only; `is_structurally_sane()` added as a light
  structural check; dubious images are never auto-formatted.
- CR22-03 (MEDIUM): **resolved by a real fix**. The read-back RMW base could
  re-trigger poll reset (latched bit 3) or clear power-on (bit 7) on unrelated
  upper-lane subword writes. `Cdrom::rmw_base()` now merges against write-latch
  state only (select latch; poll enable bits 0-2). FIFO paths unchanged.
  Regression tests cover reset/power-on/select/data-FIFO preservation for
  8-bit and 16-bit, high and low lanes.
- CR22-04 (MEDIUM): **resolved**. Old unconditional-format expectations replaced;
  11-case matrix covered (missing, empty, all-zero, valid, partial-header,
  short-content, oversized-content, dubious-header, guest-write persistence,
  bus-level persistence, reload).
- CR22-05 (LOW): **follow-up, unchanged semantics**. Fresh/auto-formatted and
  preserved loads are non-dirty; only guest writes set dirty. No behavior change
  needed this round.

Fresh-format preservation (R22 gains kept): `new_is_formatted_full_image`,
`missing_file_loads_as_formatted_image`, `empty_file_loads_as_formatted_image`,
`regular_size_all_zero_loads_as_formatted_image` all pass; DiscLabel +
anchor/free layout unchanged.

## Worker A (ControlPort / SWI 0x10025) — commits `422af92`, `0ac3da4`, `156e17d`, `6ed6374` (docs only, no product fix)

Four iterations, each narrowing the first divergence; no speculative fix was applied
(root cause not proven to an emulator defect). Full evidence: `docs/phase2-r23-a-ledger.md`.

- Iter 1: ControlPort type-commit source byte is 0 on **both** Opera (normal) and
  RePlay — the R22 "type source = 0" hypothesis is **REFUTED** as root cause.
  First divergence found later in the path.
- Iter 2: RePlay receives a 31-byte XBUS PIO copy where Opera receives 2 bytes.
- Iter 3: same-BIOS control — RePlay+fixed BIOS reproduces the ABORT identically
  (BIOS-version hypothesis **REFUTED**). The 31-byte payload is a genuine
  `CMD_ABORT` (0x08) response (`ABORT_FLUSH_RESPONSE_LEN=31`); Opera's equivalent
  copies are 2-byte `SET_MODE` (`09 e3`) responses.
- Iter 4: ABORT is an intentional guest send through the drain-then-send routine
  (`0x2aa70`, caller case-3 dispatch `0x2b738`); immediately-before drained bytes
  (`0x10, 0xe3`) look like a normal 2-byte response. Upstream reason for choosing
  case 3 / ABORT over SET_MODE is **UNKNOWN** — not isolated.

SWI 0x10025 verdict (unchanged): still returns `0xD13D1014`.
Supervisor independent raw-JSON check on the integrated binary (fixed BIOS,
`--break-pc 0x3fa28 --json`, schema inspected): top-level `registers.r[]` with
`r[0]=3510439956 (0xD13D1014)`, `r[1]=0x93`, `r[14]=3`, `pc=260648 (0x3fa28)`,
`cpsr=0x20000010`, mode `usr`, frame 812. Matches Worker A's claim; no success overclaim.

Boot stage: unchanged — Operator idle / S5 error path after the SWI failure;
no S6, no title screen. Alpha criteria: game boot FAIL, title NOT_RUN/FAIL,
play/render/input/audio/save/load/retention NOT_RUN (blocked upstream).

## Gates run by supervisor on integrated HEAD

- `cargo fmt --all --check` => PASS
- `cargo test --workspace` => PASS (611 tests across suites, 0 failed)
- `cargo clippy --workspace --all-targets` => exit ok; warnings are pre-existing
  (one new test-only redundant-cast warning fixed in `c204a9b`)
- `cargo build --release -p replay3do-cli -p replay3do-libretro` => PASS
- `scripts/check-libretro-abi.sh` => PASS (25 required symbols exported)
- `replay3do verify --frames 5 --json` => PASS_WITH_BLOCKED_ENVIRONMENT
  (no BIOS/disc supplied to that harness; boot verification is separate, above)

## Outcome conditions (self-assessment, pending independent review)

- A ALPHA_MILESTONE: **not achieved** (boot still blocked at SWI 0x10025).
- B1 BOOT_BREAKTHROUGH: **not achieved** (no S6).
- B2 HARDWARE_ADVANCED: **achieved via CR22-03** (proven XBUS poll RMW defect fixed
  with regression tests). No ControlPort product fix.
- B3 ROOT_CAUSE_ESTABLISHED: **not achieved** (narrowed to guest ABORT-vs-SET_MODE
  decision input; emulator defect not proven).
- B4 REFERENCE_COMPARISON_ESTABLISHED: **achieved** (new Opera-vs-RePlay evidence:
  refuted type-source hypothesis, ABORT identity, same-BIOS control, send path).
- B5 REVIEW_BLOCKERS_RESOLVED: **achieved pending independent review** (CR22-01..04
  fixed/proven; fresh-format boot path preserved and spot-checked).
- C MERGE_READY: **not claimed** (depends on reviewer BLOCKER count and Required CI
  on the pushed branch; licenses remains owner-held FAILURE on PR #19's rollup).
- D PARTIAL_CHECKPOINT: **achieved** (B2+B4+B5, with B5 pending review confirmation).

## Next precise step (Round 24 start point)

Capture, on Opera+fixed BIOS, the equivalent of RePlay's `0x2b738` case-3 dispatch:
what guest-visible value (poll/status/response byte/loop state) selects ABORT on
RePlay but SET_MODE on Opera. Breakpoints: RePlay `0x2aa5c` (ABORT byte write,
frame 512 fixed BIOS), `0x2b738`, `0x2bc1c` (r5=3). Compare the drained response
interpretation and any preceding poll-loop iteration counts on both emulators.
