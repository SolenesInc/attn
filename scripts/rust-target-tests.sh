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
ATTN_RUST_CLI_PROFILE="${ATTN_RUST_CLI_PROFILE:-debug}" bash scripts/rust-cli.sh build --out "$work/bin/attn"
bash scripts/build-libghostty-vt.sh
bash scripts/build-attnd-linked.sh
(cd rust && cargo build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver)
# With its debug info attnd is 645 MB, and the update tests held 7.1 GB of its copies in memory (2026-12-25).
[ "$(uname)" = Darwin ] || strip "$work/bin/attnd" "$work/bin/attn"
export ATTN_E2E_BIN="$work/bin/attn" ATTN_TERMINALS_DRIVER="$PWD/rust/target/debug/examples/backend_driver" ATTN_LINKS_DRIVER="$PWD/rust/target/debug/examples/bridge_driver" ATTN_TEST_HISTORY_DIR="$work/history"

# Two lanes that link the same new set of variants at once can fail, so both get this one.
ATTN_TEST_PTY_HOST_VARIANTS="$(bash scripts/lib/rust-build-store.sh provide-variants "$PWD/pty-host/test-variants")"
export ATTN_TEST_PTY_HOST_VARIANTS

packages=()
while IFS= read -r package; do packages+=("$package"); done < <(awk '!seen[$1]++ { print $1 }' "$work/tests")
# A package runs its tests one after another on about one core. On macos-15, which has three, 500 names at a time in one
# lane took up to 711 s of test-go.sh's 1,200 s (2026-12-26, run 51980815711).
lanes=2
names_at_a_time=350
run_lane() {
  local names failed=0
  while IFS= read -r names; do
    ./scripts/test-go.sh --packages -count 1 "${@:2}" -run "^(${names// /|})\$" "${packages[@]}" </dev/null || failed=1
  done < <(awk -v lanes="$lanes" -v lane="$1" 'NR % lanes == lane { print $2 }' "$work/tests" | xargs -r -n "$names_at_a_time")
  return "$failed"
}
pids=()
for ((lane = 0; lane < lanes; lane++)); do
  run_lane "$lane" "$@" 2>&1 | awk -v lane="$lane" '{ print "lane " lane ": " $0; fflush() }' &
  pids+=("$!")
done
failed=0
for pid in "${pids[@]}"; do wait "$pid" || failed=1; done
exit "$failed"
