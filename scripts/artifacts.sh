#!/usr/bin/env bash
# Build and checksum the release artifacts.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --workspace

out=artifacts/v0.1.0-alpha.1
mkdir -p "$out"
cp target/release/replay3do "$out/"
cp target/release/replay3do-gui "$out/"
cp target/release/libreplay3do_libretro.so "$out/"
sha256sum "$out"/* | tee "$out/SHA256SUMS"
