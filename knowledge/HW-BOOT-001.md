---
id: HW-BOOT-001
kind: uncertain
title: 3DO boot sequence and Opera Boot observations
status: draft
summary: The real Opera Boot ROM runs in RePlay3DO and loads the in-disc 3DO OS; game boot is not reached.
open_questions:
  - Which exact condition makes the Boot ROM leave the ROM delay/fill loops and enter the DRAM CD/XBUS routines?
  - Why does the XBUS DMA completion bit never get set during boot in RePlay3DO?
  - Which 3DO-specific CDB is 0x83?
concepts: []
---

Observed facts (2026-12-22):

* Opera Boot is a standalone 131072-byte GPL-2.0-only ROM from
  `trapexit/opera-boot`, sha256 `6cbd0664...`, embedded compressed in Opera's
  `opera_boot.h`. It is not HLE and must not be committed to RePlay3DO.
* The Boot ROM derives its stack pointer from MADAM `MSYSBITS`; the encoding is
  `(DRAM MiB << 4) | VRAM MiB` (0x21 for 2 MiB DRAM + 1 MiB VRAM).
* ROM instruction fetch is far more expensive than DRAM (Opera models ROM at
  35/2 cycle units), which dominates early boot timing.
* In the Opera reference the RAM at frame 600 contains the loaded 3DO OS
  (`CD001`, `Sherry`, `Operator` strings).
* RePlay3DO loads the in-disc OS into DRAM (round 10) but does not reach game boot.

Related implementation: `crates/replay3do-core/src/bus.rs`,
`crates/replay3do-madam/src/lib.rs`, `crates/replay3do-clio/src/lib.rs`.
