#!/usr/bin/env bash
# Compare a 5DO reference instruction trace with RePlay3DO.
#
# Required environment:
#   BIOS      path to the boot ROM image
#   DISC      path to the disc image (cue/iso/...)
#   FIVE_DO   path to the FiveDo.Cli executable
#
# Optional:
#   FRAMES    frames to trace (default 10)
#   RING      instruction ring size (default 3000000)
#   REPLAY3DO path to the replay3do binary (default target/debug/replay3do)
#
# The traces are written to a temporary directory and deleted afterwards:
# they contain BIOS instruction words and must not be committed. Extra
# arguments are passed to `replay3do trace-diff` (for example
# --ignore-field cpsr).
set -euo pipefail
cd "$(dirname "$0")/.."

: "${BIOS:?set BIOS to the boot ROM path}"
: "${DISC:?set DISC to the disc image path}"
: "${FIVE_DO:?set FIVE_DO to the FiveDo.Cli path}"
FRAMES=${FRAMES:-10}
RING=${RING:-3000000}
REPLAY3DO=${REPLAY3DO:-target/debug/replay3do}

if [[ ! -x "$REPLAY3DO" ]]; then
  echo "building $REPLAY3DO" >&2
  cargo build -p replay3do-cli >&2
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

echo "== 5DO reference (frames=$FRAMES, ring=$RING)" >&2
"$FIVE_DO" trace "$DISC" --bios "$BIOS" \
  --frames 0 --trace-frames "$FRAMES" --ring "$RING" --out "$work/reference.txt" >&2

echo "== RePlay3DO (frames=$FRAMES, ring=$RING)" >&2
"$REPLAY3DO" trace --bios "$BIOS" --disc "$DISC" --frames "$FRAMES" \
  --instructions "$work/replay3do.txt" --instruction-limit "$RING" >&2

echo "== diff" >&2
"$REPLAY3DO" trace-diff "$work/reference.txt" "$work/replay3do.txt" \
  --format instruction --context 4 --window 4096 --ignore-field cpsr "$@"
