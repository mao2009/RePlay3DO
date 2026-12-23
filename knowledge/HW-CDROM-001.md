---
id: HW-CDROM-001
kind: uncertain
title: 3DO CD-ROM XBUS packet protocol
status: draft
summary: The 3DO CD drive is driven by 7-byte packets at 0x580, with responses at 0x580 and data at 0x5C0; read packets carry MSF addresses.
open_questions:
  - Which poll bits gate sector data transfer after a read packet?
  - What is the full command list (only 0x82, 0x8B, 0x8C, 0x8D and 0x10 were observed)?
  - What is the exact meaning of the status bit 0x82 and the terminator 0xE3?
concepts: []
---

Observed against the Opera reference while it ran the external Opera Boot ROM
and Psychic Detective Disc 1:

* Commands are 7 bytes written to CLIO `0x580`.
* Responses are read from `0x580`, terminated by `0xE3`.
* Sector data is read from `0x5C0`.
* Read command: `[0x10, m, s, f, 0, 0, count]`, LBA = (m*60+s)*75+f-150.
  Verified by matching the returned sectors to the disc image.
* Init commands observed: `0x82`, `0x8B`, `0x8C`, `0x8D`.

This is behavioural evidence, not a specification; the remaining handshake
bits are unknown.

Round 19 (see `docs/license-audit.md` §16.10): the `0x8B` and `0x8C` payloads
are now derived from the inserted disc's TOC instead of fixed bytes. The
reference's runtime `disc_data` shows that its MSF values are absolute
(LBA + 150) and that `0x8C` is the first track's TOC entry
(`res0, CDCTL, track, res1, MSF, res2`). The remaining fixed responses
(`0x82`, `0x83`, `0x8D`, `0x85`) are still reference-observed with no
independent hardware evidence.
