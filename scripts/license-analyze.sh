#!/usr/bin/env bash
# Run license-analyzer-rs over this workspace and apply the license gate.
#
# The tool is a development/CI analyzer only; it is not a runtime dependency.
# It is pinned by version and commit:
#   released v0.1.0:   commit df9dc1bf510349d46a1d29ec596c6a9ec7075fa3
#   verified dev build: commit recorded in Draft PR mao2009/license-analyzer-rs#6
# Install a fixed commit with:
#   cargo install --locked --git https://github.com/mao2009/license-analyzer-rs \
#       --rev <commit> license-cli
# or point LICENSE_ANALYZER at an existing binary. The exact commit and
# profile are printed by `license-analyzer --version` and recorded with every
# analysis.
#
# Usage: scripts/license-analyze.sh [--mode report|gate|baseline|diff] [outdir]
set -euo pipefail
cd "$(dirname "$0")/.."

MODE=report
OUT=target/license-analysis
while [ $# -gt 0 ]; do
  case "$1" in
    --mode) MODE=${2:?--mode needs a value}; shift 2 ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) OUT=$1; shift ;;
  esac
done

LA=${LICENSE_ANALYZER:-license-analyzer}
PINNED_VERSION=${LICENSE_ANALYZER_VERSION:-0.1.0}
BASELINE=${LICENSE_BASELINE:-docs/license-analysis/baseline.json}
mkdir -p "$OUT"

if ! command -v "$LA" >/dev/null 2>&1; then
  echo "license-analyzer not found; install it or set LICENSE_ANALYZER" >&2
  exit 2
fi

echo "tool: $("$LA" --version 2>/dev/null || echo "$LA (no --version)")"
if command -v sha256sum >/dev/null 2>&1; then
  echo "binary sha256: $(sha256sum "$(command -v "$LA")" | cut -d' ' -f1)"
fi

# Exit 1 means "findings", not "analysis failed": the JSON report is still
# complete. Exit 2 (configuration/input error) is a real failure.
run_report() {
  local name=$1
  shift
  local code=0
  "$LA" --path . "$@" --format json >"$OUT/$name.json" || code=$?
  if [ "$code" -gt 1 ]; then
    echo "license-analyzer $* failed with exit $code" >&2
    exit "$code"
  fi
}

run_report scan scan
run_report dependencies dependencies

# The gate validates the JSON itself (schema, version, status, summary
# consistency) instead of grepping it.
python3 scripts/license_gate.py \
  --mode "$MODE" \
  --scan "$OUT/scan.json" \
  --dependencies "$OUT/dependencies.json" \
  --baseline "$BASELINE" \
  --tool-version "$PINNED_VERSION"

echo "license analysis written to $OUT (mode $MODE)"
