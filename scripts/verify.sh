#!/usr/bin/env bash
# Reproduce the RePlay3DO quality gates.
set -euo pipefail
cd "$(dirname "$0")/.."

echo "== format"
cargo fmt --all --check

echo "== build"
cargo build --workspace

echo "== clippy"
cargo clippy --workspace --all-targets

echo "== tests"
cargo test --workspace

echo "== verify (headless)"
./target/debug/replay3do verify --frames 5 --json

echo "== mcp smoke test"
printf '%s\n%s\n%s\n' \
  '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  | ./target/debug/replay3do mcp >/dev/null

echo "== all gates passed"
