#!/usr/bin/env bash
# Run license-analyzer-rs over this workspace and apply the license gate.
#
# The tool is a development/CI analyzer only; it is not a runtime dependency.
# It is pinned by version, full commit, binary SHA-256 and build profile:
#   released v0.1.0:   commit df9dc1bf510349d46a1d29ec596c6a9ec7075fa3
#   Round 19 fixes:    commit recorded in Draft PR mao2009/license-analyzer-rs#6
# Install a fixed commit with:
#   cargo install --locked --git https://github.com/mao2009/license-analyzer-rs \
#       --rev <commit> license-cli
# or point LICENSE_ANALYZER at an existing binary. The exact commit, dirty
# flag and profile are printed by `license-analyzer --version` and recorded in
# every report.
#
# Gate mode requires the expected values; nothing is trusted just because it
# is checked out:
#   LICENSE_ANALYZER_EXPECT_COMMIT   full git SHA of the analyzer build
#   LICENSE_ANALYZER_EXPECT_SHA256   sha256 of the analyzer binary
#   LICENSE_ANALYZER_EXPECT_PROFILE  build profile (e.g. release)
#   LICENSE_ANALYZER_EXPECT_HEAD     full git SHA of this repository
#   LICENSE_ANALYZER_MANIFEST       build-provenance manifest of the binary
#
# Usage: scripts/license-analyze.sh [--mode report|gate|baseline|diff] [outdir]
set -euo pipefail
cd "$(dirname "$0")/.."

MODE=report
OUT=target/license-analysis
while [ $# -gt 0 ]; do
  case "$1" in
    --mode) MODE=${2:?--mode needs a value}; shift 2 ;;
    -h|--help) sed -n '2,26p' "$0"; exit 0 ;;
    *) OUT=$1; shift ;;
  esac
done

LA=${LICENSE_ANALYZER:-license-analyzer}
BASELINE=${LICENSE_BASELINE:-docs/license-analysis/baseline.json}
CONTRACT=${LICENSE_CONTRACT:-license.contract.toml}
mkdir -p "$OUT"

if ! command -v "$LA" >/dev/null 2>&1; then
  echo "license-analyzer not found; install it or set LICENSE_ANALYZER" >&2
  exit 2
fi

# Resolve the real binary so the hash describes what is executed.
LA_PATH=$(command -v "$LA")
if command -v readlink >/dev/null 2>&1; then
  LA_PATH=$(readlink -f "$LA_PATH" 2>/dev/null || echo "$LA_PATH")
fi
VERSION_OUT=$("$LA" --version 2>/dev/null || true)
echo "tool: $LA_PATH"
echo "version: $VERSION_OUT"
if command -v sha256sum >/dev/null 2>&1; then
  TOOL_SHA256=$(sha256sum "$LA_PATH" | cut -d' ' -f1)
else
  TOOL_SHA256=""
fi
echo "binary sha256: ${TOOL_SHA256:-unavailable}"

TOOL_COMMIT=$(printf '%s\n' "$VERSION_OUT" | sed -n 's/.*commit \([0-9a-fA-F]*\), dirty.*/\1/p')
TOOL_DIRTY=$(printf '%s\n' "$VERSION_OUT" | sed -n 's/.*dirty \([a-z]*\), profile.*/\1/p')
TOOL_PROFILE=$(printf '%s\n' "$VERSION_OUT" | sed -n 's/.*profile \([A-Za-z0-9_-]*\).*/\1/p')
TOOL_COMMIT=${TOOL_COMMIT:-unknown}
TOOL_DIRTY=${TOOL_DIRTY:-unknown}
TOOL_PROFILE=${TOOL_PROFILE:-unknown}

HEAD=$(git rev-parse HEAD 2>/dev/null || true)
REPOSITORY=$(git remote get-url origin 2>/dev/null || true)

# Exit 1 means "findings", not "analysis failed": the JSON report is still
# complete. Exit 2 (configuration/input error) is a real failure for scan and
# dependencies; for check the JSON still carries the diagnosis, so it is kept
# and the gate decides.
run_report() {
  local name=$1
  local max_code=$2
  shift 2
  local code=0
  "$LA" --path . "$@" --format json >"$OUT/$name.json" || code=$?
  if [ "$code" -gt "$max_code" ]; then
    echo "license-analyzer $* failed with exit $code" >&2
    exit "$code"
  fi
}

# The same contract path is used by every command so that their configuration
# digests agree.
CONTRACT_ARGS=()
if [ -f "$CONTRACT" ]; then
  CONTRACT_ARGS=(--contract "$CONTRACT")
fi
run_report scan 1 scan ${CONTRACT_ARGS[@]+"${CONTRACT_ARGS[@]}"}
run_report dependencies 1 dependencies ${CONTRACT_ARGS[@]+"${CONTRACT_ARGS[@]}"}

CHECK_ARGS=()
if [ -f "$CONTRACT" ]; then
  run_report check 2 check ${CONTRACT_ARGS[@]+"${CONTRACT_ARGS[@]}"}
  CHECK_ARGS=(--check "$OUT/check.json")
else
  echo "contract: $CONTRACT not found; check is NOT run (this is not a pass)"
fi

GATE_ARGS=(
  --mode "$MODE"
  --scan "$OUT/scan.json"
  --dependencies "$OUT/dependencies.json"
  --baseline "$BASELINE"
  --tool-commit "$TOOL_COMMIT"
  --tool-dirty "$TOOL_DIRTY"
  --tool-profile "$TOOL_PROFILE"
  --tool-sha256 "$TOOL_SHA256"
  --root .
  --head "$HEAD"
  --repository "$REPOSITORY"
  --expect-head "${LICENSE_ANALYZER_EXPECT_HEAD:-}"
  --expect-tool-commit "${LICENSE_ANALYZER_EXPECT_COMMIT:-}"
  --expect-tool-sha256 "${LICENSE_ANALYZER_EXPECT_SHA256:-}"
  --expect-tool-profile "${LICENSE_ANALYZER_EXPECT_PROFILE:-}"
  --build-manifest "${LICENSE_ANALYZER_MANIFEST:-}"
)
python3 scripts/license_gate.py "${GATE_ARGS[@]}" ${CHECK_ARGS[@]+"${CHECK_ARGS[@]}"}

echo "license analysis written to $OUT (mode $MODE)"
