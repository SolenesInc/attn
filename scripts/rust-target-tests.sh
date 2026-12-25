#!/usr/bin/env bash
# Runs the Go tests in scripts/rust-target-tests against the Rust attnd. Those marked go-daemon judge its commands
# beside the Go daemon.
# Arguments go to go test, such as -count 20. Their receipts stay out of the
# test history, which holds the Go attnd's.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
scripts/check-rust-target-tests
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-target-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/go"

cp "$(ATTN_RUST_ATTND_PROFILE="${ATTN_RUST_ATTND_PROFILE:-debug}" bash scripts/lib/rust-build-store.sh provide rust-attnd)" "$work/bin/attnd"
bash scripts/rust-cli.sh build --out "$work/bin/attn"
bash scripts/build-libghostty-vt.sh
bash scripts/build-attnd-linked.sh
CGO_CFLAGS="$(cat go-cgo-cflags)" go build -ldflags=-w -o "$work/go/attnd" ./cmd/attnd
cp "$work/bin/attn" "$work/go/attn"
cp "$(bash scripts/lib/rust-build-store.sh provide rust-backend-driver)" "$work/bin/backend_driver"
cp "$(bash scripts/lib/rust-build-store.sh provide rust-bridge-driver)" "$work/bin/bridge_driver"
# With its debug info attnd is 645 MB, and the update tests held 7.1 GB of its copies in memory (2026-12-25).
[ "$(uname)" = Darwin ] || strip "$work/bin/attnd"
export ATTN_E2E_BIN="$work/bin/attn" ATTN_E2E_GO_BIN="$work/go/attn" ATTN_TERMINALS_DRIVER="$work/bin/backend_driver" ATTN_LINKS_DRIVER="$work/bin/bridge_driver" ATTN_TEST_HISTORY_DIR="$work/history"
# test-go.sh provides it only for a batch that names a TestModules test, and never on CI.
# A build script of Rune reads CI, and the store keeps no build that depends on an undeclared variable.
ATTN_MODULE_CHECK_BIN="${ATTN_MODULE_CHECK_BIN:-$(env -u CI bash scripts/lib/rust-build-store.sh provide attn-module-check)}"
export ATTN_MODULE_CHECK_BIN

# run_marked MARK ARGS... runs the tests that carry MARK in their third column.
run_marked() {
  local mark="$1" names package packages=() failed=0
  shift
  while IFS= read -r package; do packages+=("$package"); done < <(awk -v mark="$mark" '!/^#/ && NF >= 2 && $3 == mark && !seen[$1]++ { print $1 }' scripts/rust-target-tests)
  # Linux caps one argument at 131,072 bytes; all 2,300 names fill 145,000. 800 at a time ran for 1,097 s of
  # test-go.sh's 1,200 s on CI (2026-12-25).
  while IFS= read -r names; do
    ./scripts/test-go.sh --packages -count 1 "$@" -run "^(${names// /|})\$" "${packages[@]}" </dev/null || failed=1
  done < <(awk -v mark="$mark" '!/^#/ && NF >= 2 && $3 == mark { print $2 }' scripts/rust-target-tests | xargs -r -n 500)
  return "$failed"
}

status=0
run_marked "" "$@" || status=$?
ATTN_E2E_DAEMON_BIN="$work/go/attn" run_marked go-daemon "$@" || status=$?
exit "$status"
