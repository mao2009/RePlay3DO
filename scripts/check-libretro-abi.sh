#!/bin/sh
# Verify that the built libretro core exports every required libretro v1
# symbol. A bare count of "retro_" symbols is not evidence: a missing
# mandatory entry point would still pass a count check (CR26-07).
set -eu

CORE=${1:-target/release/libreplay3do_libretro.so}

required="
retro_api_version
retro_cheat_reset
retro_cheat_set
retro_deinit
retro_get_memory_data
retro_get_memory_size
retro_get_region
retro_get_system_av_info
retro_get_system_info
retro_init
retro_load_game
retro_load_game_special
retro_reset
retro_run
retro_serialize
retro_serialize_size
retro_set_audio_sample
retro_set_audio_sample_batch
retro_set_controller_port_device
retro_set_environment
retro_set_input_poll
retro_set_input_state
retro_set_video_refresh
retro_unload_game
retro_unserialize
"

if [ ! -f "$CORE" ]; then
    echo "missing core: $CORE" >&2
    exit 1
fi

if ! command -v nm >/dev/null 2>&1; then
    echo "nm is required to inspect the core" >&2
    exit 1
fi
if ! nm_output=$(nm -D "$CORE" 2>&1); then
    echo "nm failed on $CORE: $nm_output" >&2
    exit 1
fi
exported=$(printf '%s\n' "$nm_output" | awk '$2 == "T" && $3 ~ /^retro_/ { print $3 }' | sort -u)
missing=0
for symbol in $required; do
    if ! printf '%s\n' "$exported" | grep -qx "$symbol"; then
        echo "MISSING: $symbol" >&2
        missing=$((missing + 1))
    fi
done
total=$(printf '%s\n' "$required" | grep -c .)
if [ "$missing" -ne 0 ]; then
    echo "libretro ABI: $missing of $total required symbols missing" >&2
    exit 1
fi
echo "libretro ABI: all $total required symbols exported"
