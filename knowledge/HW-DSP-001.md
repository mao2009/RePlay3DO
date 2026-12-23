---
id: HW-DSP-001
kind: uncertain
title: 3DO DSP instruction semantics
status: draft
summary: The DSP tag format and ALU opcode table are partially implemented, but the register-file mapping, conditional branches and clock domain are not confirmed.
open_questions:
  - Is the DSP program fetched from data memory (as the reference implementation indexes NMem) or from instruction memory?
  - Which clock domain drives the 44.1 kHz DAC cadence (ARM 12.5 MHz cycles vs the 25 MHz system clock)?
  - What is the exact BRCONDTAB condition encoding for conditional branches?
concepts: []
---

These are recorded as open questions instead of being guessed. The current DSP
executes the ALU subset, counts unsupported encodings and never fabricates
audio for instructions it did not execute.

Provenance: the barrel-shifter case-to-operation assignment, the CLIP
constants and the feedback bit composition are reference-derived, not
independently derived; see `docs/license-audit.md` §16.1.
