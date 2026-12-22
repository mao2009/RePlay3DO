#!/usr/bin/env bash
# Run the RePlay3DO libretro core under RetroArch 1.22.2 in a headless X server.
#
# Verified on 2025-12-22 against HEAD 9a450e9:
#   - RetroArch loads target/debug/libreplay3do_libretro.so
#   - the core initialises (320x240, 60 fps, 44100 Hz), runs 600 frames of
#     "D no Shokutaku (Japan) (Disc 1).cue", writes a 960x720 screenshot and
#     exits 0.
#
# Prerequisites (already present on this machine):
#   /opt/retroarch/retroarch                     RetroArch 1.22.2 binary
#   /tmp/ra-dgame/jackroot/usr/lib/x86_64-linux-gnu/libjack.so.0
#                                               RetroArch links against libjack
#   /tmp/ra-dgame/config/retroarch/retroarch.cfg base config
#   /tmp/ra-dgame/config/ra.cfg                  display/audio/input overrides
#   /tmp/opera-boot-1m.bin                       valid 1 MiB 3DO BIOS
#                                               (/tmp/opera-boot.bin is only
#                                               128 KiB and is rejected)
#   /home/loach/rom/3do/...                     content
#
# Usage: scripts/retroarch-run.sh [content.cue]
#   Override any of the variables below through the environment, e.g.
#     RA_BIN=/opt/retroarch/retroarch MAX_FRAMES=1200 scripts/retroarch-run.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# --- RetroArch binary and shared libraries -------------------------------
RA_BIN="${RA_BIN:-/opt/retroarch/retroarch}"
# RetroArch is dynamically linked against libjack.so.0, which is not installed
# system-wide; the private copy lives in the unpacked Debian package tree.
JACK_LIB_DIR="${JACK_LIB_DIR:-/tmp/ra-dgame/jackroot/usr/lib/x86_64-linux-gnu}"

# --- Core ----------------------------------------------------------------
# Built with: cargo build -p replay3do-libretro
CORE="${CORE:-$ROOT/target/debug/libreplay3do_libretro.so}"

# --- Content -------------------------------------------------------------
CONTENT="${1:-${CONTENT:-/home/loach/rom/3do/D no Shokutaku (Japan)/D no Shokutaku (Japan) (Disc 1).cue}}"

# --- BIOS and RetroArch directories --------------------------------------
# The core searches the frontend system directory for a BIOS file whose name
# starts with panafz / contains 3do, opera or bios and ends in .bin/.rom/.3do.
BIOS_SRC="${BIOS_SRC:-/tmp/opera-boot-1m.bin}"
SYSTEM_DIR="${SYSTEM_DIR:-/tmp/ra-dgame/system}"
SAVE_DIR="${SAVE_DIR:-/tmp/ra-dgame/saves}"
STATE_DIR="${STATE_DIR:-/tmp/ra-dgame/states}"
CONFIG_DIR="${CONFIG_DIR:-/tmp/ra-dgame/config}"
RA_CFG="${RA_CFG:-$CONFIG_DIR/retroarch/retroarch.cfg}"
RA_APPEND_CFG="${RA_APPEND_CFG:-$CONFIG_DIR/ra.cfg}"

# --- Headless display ----------------------------------------------------
# Xvfb with a 1280x1024x24 screen; Mesa llvmpipe provides the GL core context.
DISPLAY_NUM="${DISPLAY_NUM:-99}"
XVFB_SCREEN="${XVFB_SCREEN:-1280x1024x24}"

# --- Logging / run length ------------------------------------------------
LOG_DIR="${LOG_DIR:-/tmp/ra-dgame/logs}"
LOG_FILE="${LOG_FILE:-$LOG_DIR/replay3do-retroarch.log}"
MAX_FRAMES="${MAX_FRAMES:-600}"
SCREENSHOT="${SCREENSHOT:-$LOG_DIR/replay3do-frame${MAX_FRAMES}.png}"

# -------------------------------------------------------------------------
mkdir -p "$SYSTEM_DIR" "$SAVE_DIR" "$STATE_DIR" "$LOG_DIR"

# The core rejects BIOS images that are not 512 KiB, 1 MiB or 2 MiB, so install
# the known-good 1 MiB image under a name the core recognises.
if [[ ! -f "$SYSTEM_DIR/opera-boot.bin" ]] || \
   [[ "$(stat -c %s "$SYSTEM_DIR/opera-boot.bin")" != "$(stat -c %s "$BIOS_SRC")" ]]; then
  cp -f "$BIOS_SRC" "$SYSTEM_DIR/opera-boot.bin"
fi

# Start Xvfb only when the display socket for :NN does not exist yet.
if [[ ! -e "/tmp/.X11-unix/X${DISPLAY_NUM}" ]]; then
  Xvfb ":${DISPLAY_NUM}" -screen 0 "$XVFB_SCREEN" -nolisten tcp >"$LOG_DIR/xvfb.log" 2>&1 &
  for _ in $(seq 1 50); do
    [[ -e "/tmp/.X11-unix/X${DISPLAY_NUM}" ]] && break
    sleep 0.1
  done
fi

export DISPLAY=":${DISPLAY_NUM}"
export LD_LIBRARY_PATH="${JACK_LIB_DIR}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

# --max-frames makes RetroArch exit after a fixed number of frames; the
# screenshot proves that the core rendered through the frontend. Exit code 0
# plus "Unloading game..." in the log is the runtime-success evidence.
status=0
"$RA_BIN" \
  -L "$CORE" \
  -c "$RA_CFG" \
  --appendconfig "$RA_APPEND_CFG" \
  --verbose \
  --max-frames="$MAX_FRAMES" \
  --max-frames-ss \
  --max-frames-ss-path="$SCREENSHOT" \
  "$CONTENT" >"$LOG_FILE" 2>&1 || status=$?
echo "RetroArch exit status: $status"
echo "Log:        $LOG_FILE"
echo "Screenshot: $SCREENSHOT"
exit "$status"
