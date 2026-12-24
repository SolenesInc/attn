#!/usr/bin/env bash
# Runs internal/enginecompare, the Go daemon beside the Rust one, on a made-up
# source (scripts/enginecompare-source) and without a network, as CI does.
# Its receipts stay out of the test history.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-enginecompare.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/compare"

cp "$(bash scripts/lib/rust-build-store.sh provide rust-attnd)" "$work/bin/attnd"
bash scripts/rust-cli.sh build --out "$work/bin/attn"
(cd rust && cargo build --locked --release -p attn-rt --example answer_store)
(cd rust && cargo build --locked --release -p attn-store --example answer_calls)
(cd rust && cargo build --locked --release -p attn-network --example cloudlink_home)
go run ./scripts/enginecompare-source "$work/source.db"
export ATTN_TEST_HISTORY_DIR="$work/history"
./scripts/test-go.sh --packages -run '^$' ./internal/enginecompare

unshare --user --map-current-user --keep-caps --net env \
  ATTN_COMPARE_SOURCE="$work/source.db" ATTN_COMPARE_DIR="$work/compare" \
  ATTN_COMPARE_ANSWER_STORE="$PWD/rust/target/release/examples/answer_store" ATTN_COMPARE_ATTN="$work/bin/attn" \
  ATTN_COMPARE_ANSWER_CALLS="$PWD/rust/target/release/examples/answer_calls" \
  ATTN_COMPARE_CLOUDLINK_HOME="$PWD/rust/target/release/examples/cloudlink_home" \
  bash -c 'ip link set lo up && ./scripts/test-go.sh --packages -v -count 1 ./internal/enginecompare'
