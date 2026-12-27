#!/usr/bin/env bash
# Runs the Go tests in scripts/rust-target-tests against the Rust attnd.
# A first argument --part runs a part of them:
#   --part drivers    internal/bridge and internal/ptybackend, which reach the Rust code through small programs. Without
#                     those programs, as in test-go.sh, the same tests judge the Go code.
#   --part K/N        every Nth test of the list, from the Kth, for a machine that shares the list with others.
# Other arguments go to go test, such as -count 20. Their receipts stay out of the test history.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
scripts/refuse-full-list "scripts/rust-target-tests.sh $*" "./scripts/test-go.sh --packages -run '^TestName$' ./internal/daemon"
scripts/check-rust-target-tests
part=all
if [ "${1:-}" = --part ]; then
  part="$2"
  shift 2
fi
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-rust-target-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"
case "$part" in
  all) chosen=1 ;;
  drivers) chosen='$1 == "./internal/bridge" || $1 == "./internal/ptybackend"' ;;
  [1-9]/[1-9]) chosen="NR % ${part#*/} == ${part%/*} % ${part#*/}" ;;
  *) echo "rust-target-tests: no part $part" >&2; exit 2 ;;
esac
awk '!/^#/ && NF >= 2' scripts/rust-target-tests | awk "$chosen" >"$work/tests"
[ -s "$work/tests" ] || { echo "rust-target-tests: the part $part holds no test" >&2; exit 2; }

cp "$(ATTN_RUST_ATTND_PROFILE="${ATTN_RUST_ATTND_PROFILE:-debug}" bash scripts/lib/rust-build-store.sh provide rust-attnd)" "$work/bin/attnd"
bash scripts/rust-cli.sh build --out "$work/bin/attn"
bash scripts/build-libghostty-vt.sh
bash scripts/build-attnd-linked.sh
(cd rust && cargo build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver)
# With its debug info attnd is 645 MB, and the update tests held 7.1 GB of its copies in memory (2026-12-25).
[ "$(uname)" = Darwin ] || strip "$work/bin/attnd"
export ATTN_E2E_BIN="$work/bin/attn" ATTN_TERMINALS_DRIVER="$PWD/rust/target/debug/examples/backend_driver" ATTN_LINKS_DRIVER="$PWD/rust/target/debug/examples/bridge_driver" ATTN_TEST_HISTORY_DIR="$work/history"
# test-go.sh provides it only for a batch that names a TestModules test, and never on CI.
# A build script of Rune reads CI, and the store keeps no build that depends on an undeclared variable.
if grep -q '^./internal/daemon ' "$work/tests"; then
  ATTN_MODULE_CHECK_BIN="${ATTN_MODULE_CHECK_BIN:-$(env -u CI bash scripts/lib/rust-build-store.sh provide attn-module-check)}"
  export ATTN_MODULE_CHECK_BIN
fi

packages=()
while IFS= read -r package; do packages+=("$package"); done < <(awk '!seen[$1]++ { print $1 }' "$work/tests")
failed=0
# Linux caps one argument at 131,072 bytes; all 2,300 names fill 145,000. 800 at a time ran for 1,097 s of
# test-go.sh's 1,200 s on CI (2026-12-25).
while IFS= read -r names; do
  ./scripts/test-go.sh --packages -count 1 "$@" -run "^(${names// /|})\$" "${packages[@]}" </dev/null || failed=1
done < <(awk '{ print $2 }' "$work/tests" | xargs -r -n 500)
exit "$failed"
