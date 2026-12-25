#!/usr/bin/env bash
# Runs the Go tests in scripts/rust-target-tests against the Rust attnd. Those marked go-daemon judge its commands
# beside the Go daemon.
# Arguments go to go test, such as -count 20. Their receipts stay out of the
# test history, which holds the Go attnd's.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
missing="$(awk '!/^#/ && NF >= 2' scripts/rust-target-tests | while read -r package name _; do
  grep -qE "^func $name\(" "$package"/*_test.go || echo "$package $name"
done)"
[ -z "$missing" ] || { printf 'scripts/rust-target-tests names tests that do not exist:\n%s\n' "$missing" >&2; exit 1; }
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-target-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/go"

cp "$(bash scripts/lib/rust-build-store.sh provide rust-attnd)" "$work/bin/attnd"
bash scripts/rust-cli.sh build --out "$work/bin/attn"
(cd rust && cargo build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver)
export ATTN_E2E_BIN="$work/bin/attn" ATTN_TERMINALS_DRIVER="$PWD/rust/target/debug/examples/backend_driver" ATTN_LINKS_DRIVER="$PWD/rust/target/debug/examples/bridge_driver" ATTN_TEST_HISTORY_DIR="$work/history"

# run_marked MARK ARGS... runs the tests that carry MARK in their third column.
run_marked() {
  local mark="$1" names package packages=() failed=0
  shift
  while IFS= read -r package; do packages+=("$package"); done < <(awk -v mark="$mark" '!/^#/ && NF >= 2 && $3 == mark && !seen[$1]++ { print $1 }' scripts/rust-target-tests)
  # Linux caps one argument at 131,072 bytes; all 2,300 names fill 145,000.
  while IFS= read -r names; do
    ./scripts/test-go.sh --packages -count 1 "$@" -run "^(${names// /|})\$" "${packages[@]}" </dev/null || failed=1
  done < <(awk -v mark="$mark" '!/^#/ && NF >= 2 && $3 == mark { print $2 }' scripts/rust-target-tests | xargs -r -n 800)
  return "$failed"
}

status=0
run_marked "" "$@" || status=$?

bash scripts/build-libghostty-vt.sh
bash scripts/build-attnd-linked.sh
CGO_CFLAGS="$(cat go-cgo-cflags)" go build -ldflags=-w -o "$work/go/attnd" ./cmd/attnd
cp "$work/bin/attn" "$work/go/attn"
ATTN_E2E_DAEMON_BIN="$work/go/attn" run_marked go-daemon "$@" || status=$?
exit "$status"
