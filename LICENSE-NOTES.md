# License Notes

RePlay3DO **does not have a finalized license yet**. The license is an Owner
decision and has not been made in this development session.

Until the Owner records a decision:

* Do not assume any open-source license. No permission to copy, modify or
  redistribute is granted by this repository beyond what applicable law allows.
* Do not publish crates, binaries or releases.
* The dependency licenses and the Opera/FreeDO credit obligations described in
  `THIRD_PARTY_NOTICES.md` must be respected by whatever license is chosen.

Candidate directions (for the Owner to decide, not a decision):

1. A permissive license (e.g. MIT/Apache-2.0 dual) for the original Rust code,
   with the third-party notices preserved.
2. A copyleft license if the project wants modifications to stay open.
3. Another arrangement compatible with the non-commercial terms attached to
   knowledge derived from Opera/FreeDO sources.

Recorded status: `BLOCKED_LICENSE` - pending Owner approval.

## Audit update (round 4)

`docs/license-audit.md` records **`PROVENANCE_REVIEW_REQUIRED`** with MIT as the
recommended direction:
the project's Rust code is original and can be MIT licensed, linked
dependencies are permissive and keep their own notices, and no copyleft or
proprietary code is linked. Opera Boot is an external GPL-2.0-only test ROM and
is not distributed.

Caveats: the Opera/FreeDO credit and non-commercial-use question needs Owner or
legal review before an `MIT_ADOPTION_READY` verdict, and two supply-chain advisories (`bincode` unmaintained, `zip`
advisories through `zmd-core`) are tracked separately.

No LICENSE file and no `license` field have been added: the MIT decision is the
Owner's.

## Round 7 audit verdict

`docs/license-audit.md` §13 records **`MIT_ADOPTION_PENDING_LEGAL_REVIEW`**:
technical independence is supported (no copied or translated reference code
found; 0 LIKELY_COPY), dependencies are permissive, and the unresolved item is
the legal effect of the FreeDO/Opera knowledge and commercial-use clause on
independently written code. MIT remains the Owner's preferred direction; no
LICENSE file or license field has been added.
