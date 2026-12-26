#!/usr/bin/env bash
# Practises the switch of a home from the Go daemon to the Rust one, back, and to Rust again, on made-up data, with a
# kill of the daemon in each step. Both daemons come from this checkout. ATTN_PRACTICE_RUST names an attn with a Rust
# attnd beside it that is built already.
# Arguments go to go test, such as -count 2. One round took 7 to 20 minutes on 2026-12-25.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-switch-practice.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"

if [ -z "${ATTN_PRACTICE_RUST:-}" ]; then
  cp "$(bash scripts/lib/rust-build-store.sh provide rust-attnd)" "$work/bin/attnd"
  bash scripts/rust-cli.sh build --out "$work/bin/attn"
  export ATTN_PRACTICE_RUST="$work/bin/attn"
fi
ATTN_TEST_HISTORY_DIR="$work/history" ./scripts/test-go.sh --packages -v -count 1 -timeout 60m \
  -run '^(TestTheSwitchToTheRustDaemonAndBack|TestTheSwitchOfAHomeThatSystemdRuns)$' "$@" ./cmd/attnd
