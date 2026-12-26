# Phase 2 Round 14 — Supervisor ledger (PARTIAL_CHECKPOINT candidate)

Supervisor: Muse Ember 1.1 (`PI_MODEL=muse-ember-1.1`, `PI_PROVIDER=opencode-go`).
Workers: Lane A/B/C `opencode-go/hy4-flash`, Lane D
`opencode-go/iceman-contributor-free`, reviewer `opencode-go/hy4-flash`.
Billing UNKNOWN. Evaluator/Enforcer improvement DEFERRED_BY_OWNER (O-14-02);
existing gate run only. CPU timing improvement DEFERRED (O-14-03) except
causally-proven fixes (none found).

Base: PR #19 R13 end `d16935f` (local == remote at start). Policy frozen
(round12 mission, file sha256 `c073f673…`, digest `sha256:702f7093…`);
gate base = `d16935f` (R13 final) for the R14 evaluated range.

## Special Advisor outcome (O-14-04)

GPT Luna (`openai/gpt-6-luna`) launch via opencode-go route failed with 403
(Model access disabled in workspace). Retry via openai route produced a
response whose own text states the GPT Luna launch failed and presents it as
a read-only technical review, NOT independent GPT Luna advice. Recorded
honestly: **advisor unavailable**; the produced review text was treated only
as hypothesis input (its suggestions — observe Wait/Signal/IO-completion in
f220–221, suspect XBUS DONE/FIQ ordering — that suspicion was not supported by
Lane B/C (DONE set, bit29 dispatched/cleared); only the Wait/Signal
observation framing coincides). Not evidence. No advisor approval was used as review.

## Lane A (CR-R13-01): free-list divergence REFUTED as a defect

After normalizing two reporting conventions (FiveDo watch prints PC+4;
size=1 byte addresses mirrored addr^3), ours' 50 non-zero anchor writes are
an EXACT PREFIX of FiveDo's 175 (pc/addr/width/value match; r0–r3 match
except one stale sample). Init sequence identical (two 112-byte zero passes,
list-header init at `0x14b68..0x14ba8`, 10 aligned alloc/free pairs ending
`[0x37fbc]=0x43b20` at the same aligned event ours-f220 = ref-f89).
The R13 "different chains" were a frame-asynchronous snapshot artifact:
ref's `0x36520/0x371b0` chain appears 26 allocator events later (f115–116),
and ours' supposedly divergent chain is reproduced verbatim by ref at
f89–f92. First divergence is a MISSING write at aligned event #50
(ref f91: pc `0x14188` writes `[0x37fb4]=0x36b40`, r0=`0x364d0`,
r1=`0x36b40`, lr=`0x1d4cc`); ours has zero anchor writes f221–f400 because
guest progress stalls before that allocator call. Stall originates upstream of the allocator (guest progress / completion
signalling path); cause unisolated — not in the allocator itself.

## Lane B (CR-R13-02): loader task blocking condition located

- Last loader action: init task created f214 (SWI 0x1002a at `0x40088`).
  Final SWI of the run: f220 SWI 0x10025 at `0x3fa24`
  (args r4=`0x40f00`, r3=`0xeb00074a`) — the module-load request — which
  has no `swi_return` (call id=157 in flags2 trace; the 9 `swi_unmatched`
  events are unrelated supervisor returns with no matching SWI frame).
- Handler path `0x18468 → 0x1bd1c → 0x19f90 → 0x1bb38 → 0x1bc38 → 0x1dfd4 →
  0x1cf38 → 0x1c8bc..0x1c8e8 → 0x1fd0c → 0x1869c` switches to user at
  `0x284ec` (Operator idle loop) instead of returning; scheduler priority
  search finds no ready server task.
- Post-DMA loop (484,756 iterations): `0x284e8 LDR r0,[r13]` with
  r13=`0x360cc`, shifting the word left until 0 (after 31 iterations) and
  staying 0; no kernel signal ever writes `0x360cc`. XBUS DMA completion
  FIQ (bit29) IS dispatched (`0x2ae70`) and cleared (`0x21f70`) in ours —
  completion notification at HW level is present.
- Precise blocker: the kernel-side server task that should service the
  module-load request (and reply to SWI 0x10025) never becomes ready in
  ours. Why it is not readied (signal/message path from DMA completion to
  that task) is UNKNOWN; no single-line CLIO/XBUS defect proven.
  (Lane B's INT_AUDIO candidate is downstream: audio folio itself never
  registers in ours, so bit11 absence is effect, not established cause.)

## Lane C (CR-R13-03): payloads exact, DMA semantics sound

- Ours staging sectors LBA306–309 are BYTE-EXACT vs disc MODE1 payloads
  (full hashes in /tmp/r14-wC/payload.json). Ref f400 staging differs only
  because buffers were reused after relocation (expected).
- Size semantics: guest programs MADAM len `0x7fc` (=2048 bytes) in BOTH;
  ours' `0x800` event length is transferred_bytes, not the register.
  DONE bit + FIQ bit29 set in both models. No payload/size defect.

## CR-R13-04/05/06/07 + Lane D

- Frame-only comparisons reclassified: event-aligned comparisons used
  throughout (allocator event #50, SWI sequences, DMA events).
- Observation-scope wording corrected (entry non-execution claims are
  bounded to traced windows; 812f baseline re-verified exact by Lane D
  with explicit --frames 812: cycles 169166413, instr 128746953, SWI 158,
  FIQ 1365, PC 0x284e8 — EXACT MATCH).
- Preservation: exp branch remote tip `a6cf574…` confirmed; patch sha256
  `67ff8992…` matches; lane reports hashed (results `ea7ad0ef…`,
  laneA-report `d8cb5156…`). CR-R12-04 (`0x268fc`): still NOT RUN — no
  evidence linking it to the loader path (Lane A showed allocator state
  identical up to the stall), deprioritized per brief condition.

## Advisor adoption

Adopted (as hypotheses, tested by lanes): observe Wait/Signal/IO-completion
around f220–221 (Lane B did — found SWI 0x10025 non-return); do not assume
loader task is unscheduled (Lane B found it progressed to a non-returning
SWI and the SERVER side is missing). Not adopted: INT_AUDIO-first suspicion
(downstream effect, see above).

## Product changes

None. No causally-proven HW defect was found this round (CD/DMA exact,
allocator identical, DMA FIQ present). The remaining gap is a guest-kernel
signalling path whose HW inputs (FIQ arrived, status DONE) are present in
ours — the differing input, if any, is earlier/elsewhere (task state
before f214) and not yet isolated.

## Quality gates

Workspace tests 591 PASS (unchanged), fmt PASS, 812f baseline EXACT MATCH
(re-verified by Lane D). Evaluator gate (existing, frozen policy): see report.

## Verdict

PARTIAL_CHECKPOINT: two long-standing hypotheses refuted (free-list defect,
CD/DMA payload defect); blocker narrowed to the non-returning module-load
SWI 0x10025 and its missing server-task readiness, with all DMA/XBUS HW-visible inputs (DONE + bit29 FIQ) present; INT_AUDIO
bit11 absent, demoted downstream (see Lane B). Next: trace the server task's expected wakeup
path (which signal/port should ready it after DMA FIQ dispatch at
`0x2ae70`/`0x21f70`) and compare its task struct/queue state ours vs ref
at the aligned moment after f221.
