#!/usr/bin/env bash
# Run the RePlay3DO libretro core under RetroArch 1.22.2 in a headless X server.
#
# Verified on 2025-12-22 against HEAD 9a450e9:
#   - RetroArch loads target/debug/libreplay3do_libretro.so
#   - the core initialises (320x240, 60 fps, 44100 Hz), runs 600 frames of
#     "MEDIA-B-D1.cue", writes a 960x720 screenshot and
#     exits 0.
# Re-checked against HEAD 87b7673: the core still loads and runs, but the
# 960x720 screenshot only shows the boot/OS screen. Both available titles stop
# during OS init (the OS issues the unsupported 0x83 READ_ID CD command), so an
# exit status of 0 means "the frontend ran", not "a game started".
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
#   <content .cue path>              content (pass as argument or set CONTENT)
#
# Usage: scripts/retroarch-run.sh [content.cue]
#   Override any of the variables below through the environment, e.g.
#     RA_BIN=/opt/retroarch/retroarch MAX_FRAMES=1200 scripts/retroarch-run.sh
#     RA_EXTRA_ARGS="--audio-driver null" scripts/retroarch-run.sh game.cue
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
CONTENT="${1:-${CONTENT:-}}"
if [[ -z "$CONTENT" ]]; then
  echo "usage: $0 [content.cue] (or set CONTENT)" >&2
  exit 2
fi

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
MAX_FRAMES="${MAX_FRAMES:-600}"
# Name the default evidence after the content so runs of different titles or
# discs do not overwrite each other.
CONTENT_STEM="$(basename "${CONTENT%.*}")"
CONTENT_STEM="${CONTENT_STEM// /_}"
LOG_FILE="${LOG_FILE:-$LOG_DIR/replay3do-${CONTENT_STEM}.log}"
SCREENSHOT="${SCREENSHOT:-$LOG_DIR/replay3do-${CONTENT_STEM}-frame${MAX_FRAMES}.png}"

# Extra RetroArch arguments, split on whitespace (e.g. "--audio-driver null").
RA_EXTRA_ARGS="${RA_EXTRA_ARGS:-}"
read -r -a RA_EXTRA <<< "$RA_EXTRA_ARGS"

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
  "${RA_EXTRA[@]}" \
  "$CONTENT" >"$LOG_FILE" 2>&1 || status=$?
echo "RetroArch exit status: $status"
echo "Log:        $LOG_FILE"
echo "Screenshot: $SCREENSHOT"

# Summarise the screenshot so a fully black frame (frontend success but no
# emulated output) is visible in the script output instead of passing silently.
if [[ -f "$SCREENSHOT" ]]; then
  echo "Screenshot sha256: $(sha256sum "$SCREENSHOT" | cut -d' ' -f1)"
  if command -v python3 >/dev/null 2>&1 && python3 -c 'import PIL' >/dev/null 2>&1; then
    python3 - "$SCREENSHOT" <<'PY'
import sys
from PIL import Image
im = Image.open(sys.argv[1]).convert("RGB")
pixels = list(im.getdata())
nonblack = sum(1 for r, g, b in pixels if r or g or b)
print(
    f"Screenshot pixels: {im.width}x{im.height}, non-black {nonblack} "
    f"({100.0 * nonblack / len(pixels):.2f}%)"
)
if nonblack == 0:
    print("WARNING: screenshot is completely black (no emulated output)")
PY
  fi
fi
exit "$status"
