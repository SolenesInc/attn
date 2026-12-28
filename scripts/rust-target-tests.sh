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
# With its debug info attnd is 645 MB, 566 on a Mac, and the update tests held 7.1 GB of its copies in memory (2026-12-25).
strip "$work/bin/attnd" "$work/bin/attn"
export ATTN_E2E_BIN="$work/bin/attn" ATTN_TERMINALS_DRIVER="$PWD/rust/target/debug/examples/backend_driver" ATTN_LINKS_DRIVER="$PWD/rust/target/debug/examples/bridge_driver" ATTN_TEST_HISTORY_DIR="$work/history"

# Two lanes that link the same new set of variants at once can fail, so both get this one.
ATTN_TEST_PTY_HOST_VARIANTS="$(bash scripts/lib/rust-build-store.sh provide-variants "$PWD/pty-host/test-variants")"
export ATTN_TEST_PTY_HOST_VARIANTS

# On macos-15 the 220 tests of ./cmd/attnd in part 2/2 took 637 s in one lane, three at a time. In two lanes they took
# 730 s, and five failed. Those of ./internal/daemon run one after another, 1,851 s in one lane and 979 s in two (runs
# 51980815711 and 52285878953). A batch must end within test-go.sh's 1,200 s; 277 tests of ./cmd/attnd took 715 (run
# 51937615912).
lanes=2
names_at_a_time=200
while IFS= read -r package; do
  awk -v package="$package" '$1 == package { print $2 }' "$work/tests" | xargs -n "$names_at_a_time" | sed "s|^|$package |"
done < <(awk '!seen[$1]++ { print $1 }' "$work/tests") >"$work/batches"
run_lane() {
  local lane="$1" batch=0 failed=0 package names
  shift
  while read -r package names; do
    batch=$((batch + 1))
    [ "$lane" = 0 ] || [ "$package" != ./cmd/attnd ] || continue
    mkdir "$work/batch-$batch" 2>/dev/null || continue
    ./scripts/test-go.sh --packages -count 1 "$@" -run "^(${names// /|})\$" "$package" </dev/null || failed=1
  done <"$work/batches"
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
