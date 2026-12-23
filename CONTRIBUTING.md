# Contributing to RePlay3DO

RePlay3DO has no finalized license yet; the license is an Owner decision (see
`LICENSE-NOTES.md` and `docs/license-audit.md`). These rules apply to every
contribution in the meantime.

## License compatibility

* Contributions must be MIT-compatible: you must have the right to submit the
  work under a permissive license, and it must not add copyleft or
  non-commercial restrictions to the project.
* Do not copy code from another project without documented permission from
  that project's rights holder. Studying a reference implementation is not the
  same as copying it; see `docs/license-audit.md` for how reference-derived
  items are classified.
* Third-party dependencies must have a permissive license compatible with
  `deny.toml`. Anything else needs an explicit Owner decision first.

## Provenance disclosure

Every pull request must disclose where the code came from:

* the reference projects or documentation consulted,
* whether any code was copied, translated or adapted (and the permission for
  it, if any),
* any AI assistance and the extent of human review,
* any new dependency and its license.

Undisclosed provenance is a review blocker. The audit's provenance ledger is
`docs/license-audit.md`; keep it accurate if your change adds a
reference-derived constant, table or behaviour.

## Sign-off (DCO)

Every commit must be signed off under the Developer Certificate of Origin 1.1
(`DCO` in this repository). Add the trailer to each commit:

```
Signed-off-by: Your Name <your.email@example.com>
```

Use `git commit -s` (or `git commit --signoff`) to add it automatically. The
sign-off certifies that you wrote the contribution or have the right to submit
it under the project's license. Commits without a sign-off are not merged.
