#!/usr/bin/env bash
# Run license-analyzer-rs over this workspace.
#
# The tool is a development/CI analyzer only; it is not a runtime dependency.
# Install the pinned version with:
#   cargo install --locked --git https://github.com/mao2009/license-analyzer-rs \
#       --rev df9dc1b license-cli
# or point LICENSE_ANALYZER at an existing binary.
#
# Usage: scripts/license-analyze.sh [output-dir]
# Outputs (not committed): scan.json, dependencies.json, and check.json when a
# license contract exists.
set -euo pipefail
cd "$(dirname "$0")/.."

LA=${LICENSE_ANALYZER:-license-analyzer}
PINNED_VERSION=0.1.0
OUT=${1:-target/license-analysis}
mkdir -p "$OUT"

if ! command -v "$LA" >/dev/null 2>&1; then
  echo "license-analyzer not found; install it or set LICENSE_ANALYZER" >&2
  exit 2
fi

"$LA" --path . scan --format json >"$OUT/scan.json"
if ! grep -q "\"tool_version\": \"$PINNED_VERSION\"" "$OUT/scan.json"; then
  echo "license-analyzer is not the pinned $PINNED_VERSION release" >&2
  exit 2
fi

# Exit 1 is expected while the first-party crates have no license field; the
# JSON report is still complete.
"$LA" --path . dependencies --format json >"$OUT/dependencies.json" || true

# `check` and `provenance` need an Owner-approved contract/ledger. Running them
# without one reports a configuration error, not a clean result.
if [ -f license.contract.toml ]; then
  "$LA" --path . check --format json >"$OUT/check.json" || true
else
  echo "no license.contract.toml: skipping check (Owner license decision)" >&2
fi

echo "license analysis written to $OUT"
