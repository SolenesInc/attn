#!/usr/bin/env bash
# Runs the Go tests in scripts/rust-target-tests against the Rust attnd.
# Arguments go to go test, such as -count 20. Their receipts stay out of the
# test history, which holds the Go attnd's.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
missing="$(awk '!/^#/ && NF == 2' scripts/rust-target-tests | while read -r package name; do
  grep -qE "^func $name\(" "$package"/*_test.go || echo "$package $name"
done)"
[ -z "$missing" ] || { printf 'scripts/rust-target-tests names tests that do not exist:\n%s\n' "$missing" >&2; exit 1; }
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-target-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"

cp "$(bash scripts/lib/rust-build-store.sh provide rust-attnd)" "$work/bin/attnd"
bash scripts/rust-cli.sh build --out "$work/bin/attn"
(cd rust && cargo build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver)
names="$(awk '!/^#/ && NF == 2 { print $2 }' scripts/rust-target-tests | paste -sd'|' -)"
packages=()
while IFS= read -r package; do packages+=("$package"); done < <(awk '!/^#/ && NF == 2 && !seen[$1]++ { print $1 }' scripts/rust-target-tests)

ATTN_E2E_BIN="$work/bin/attn" ATTN_TERMINALS_DRIVER="$PWD/rust/target/debug/examples/backend_driver" ATTN_LINKS_DRIVER="$PWD/rust/target/debug/examples/bridge_driver" ATTN_TEST_HISTORY_DIR="$work/history" \
  ./scripts/test-go.sh --packages -count 1 "$@" -run "^($names)\$" "${packages[@]}"
