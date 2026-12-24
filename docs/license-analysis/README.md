# license-analyzer-rs evidence

Generated evidence for the license-analyzer-rs runs recorded in
`docs/license-audit.md` §16.8. Nothing here is legal advice.

| File | Content |
|---|---|
| `baseline.json` | Baseline schema v3: the pinned tool/run metadata (including `fingerprint_version`) plus one entry per known finding with its logical identity, content fingerprint, package/evidence record and approval state. |
| `round16-summary.json` | Machine-readable summary of the round-16 `scan` and `dependencies` runs (tool version, commit, counts, blocking diagnostics). Historical. |

Reproduce with `scripts/license-analyze.sh` and the pinned tool described in
§16.8. Raw CLI outputs contain absolute local paths and are not committed.

## Gate modes

```sh
# report: never fails on findings
scripts/license-analyze.sh --mode report

# gate: requires the pinned tool/HEAD values and a verified build manifest
LICENSE_ANALYZER_EXPECT_HEAD=$(git rev-parse HEAD) \
LICENSE_ANALYZER_EXPECT_COMMIT=<full analyzer commit> \
LICENSE_ANALYZER_EXPECT_SHA256=<analyzer binary sha256> \
LICENSE_ANALYZER_EXPECT_PROFILE=release \
LICENSE_ANALYZER_MANIFEST=<path>/build-manifest.json \
scripts/license-analyze.sh --mode gate

# refresh the baseline / show what changed
scripts/license-analyze.sh --mode baseline
scripts/license-analyze.sh --mode diff
```

`scripts/test_license_gate.py` covers the gate itself (strict JSON, duplicate
keys, approval invalidation, stale metadata, legacy approval migration).

## What the gate enforces

* The report JSON is validated strictly: required fields, types, enum values,
  `summary` consistency, `analysis_scope` and `evidence` structure. An unknown
  severity or disposition is a format error, not a non-blocking finding.
* Each report's `analysis` identity must match its command (`scan`,
  `dependencies`, `check`), the checkout HEAD and repository, and the other
  reports' tool build and configuration digest. Two reports cannot share an
  execution session.
* The analyzer binary is pinned by version, full git commit, binary SHA-256 and
  build profile; a dirty build is rejected in gate mode.
* The analyzer binary must match the build-provenance manifest (full commit,
  clean HEAD before/after, profile, artifact SHA-256 and build stamp).
* An approval is bound to the finding's fingerprint *and* all recorded content
  (id, severity, disposition, subject, message, detected, location, package
  name/version/origin, license expression, evidence). A changed finding is a
  new finding and the old approval is not carried over.
* A missing `license.contract.toml` is reported as "check not run", never as a
  compliance pass. Unapproved LIC024 findings stay blockers.
