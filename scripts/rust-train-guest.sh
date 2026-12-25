#!/usr/bin/env bash
# Runs one job of scripts/rust-train.mjs on the machine that holds its checkouts, warm target folders and build store.
#   rust-train-guest.sh first|later|judge <lane> <step> <commit> [...]
# where <step> is build, attnd, clippy, compare or "test <receipts folder> <base64 test list or -> [go test args...]".
# Everything it writes stays in ~/rust-train-judge.
set -uo pipefail

root="$HOME/rust-train-judge"
landing_turns="$HOME/.local/share/attn-linux-runner"
# 2026-12-25 on 16 threads and 15.6 GiB: debug rustc peaked at 4.1 to 10.5 GB on attnd and a test run at 4.2 to
# 7 GB, so one compile runs at a time, and one that is killed for memory runs again with no test beside it. A
# release compile does not fit: it was killed at 14G.
build_memory_max=14G
run_memory_max=8G
# Half of 16 threads: ./internal/daemon's test binary averaged 7% of one core over 11 minutes (2026-12-25).
run_cpu_quota=800%
slice=rust-train.slice
# What all jobs together may take while a landing holds its turn: half of 16 threads, and 15 GB less the 3 GB
# that are left for the landing.
landing_cpu_quota=800%
landing_memory_high=11G
landing_memory_max=12G

use_the_scripts_of_this_tool() {
  local from=origin/main base script=scripts/lib/rust-build-store.sh
  if ! grep -q copy_from_shared_store "$script"; then
    git fetch -q origin main rust-probe/s-6ck8ge 2>/dev/null || git fetch -q origin main || return 1
    git show "$from:$script" | grep -q copy_from_shared_store || from=origin/rust-probe/s-6ck8ge
    base="$(git merge-base HEAD "$from")" || return 1
    git show "$base:$script" >"$script.base" && git show "$from:$script" >"$script.tool" &&
      git merge-file -q "$script" "$script.base" "$script.tool" || return 1
    rm -f "$script.base" "$script.tool"
  fi
  mv scripts/test-go.sh scripts/test-go-of-the-commit.sh && keep_receipts >scripts/test-go.sh && chmod +x scripts/test-go.sh
}

keep_receipts() {
  cat <<'WRAPPER'
#!/usr/bin/env bash
real="$(dirname "${BASH_SOURCE[0]}")/test-go-of-the-commit.sh"
if [ -n "${ATTN_RUST_TARGET_RECEIPTS:-}" ] && [ "${1:-}" = --packages ]; then
  daemon=rust-daemon
  [ -z "${ATTN_E2E_DAEMON_BIN:-}" ] || daemon=go-daemon
  batch=1
  while [ -e "$ATTN_RUST_TARGET_RECEIPTS/$daemon-$batch.json" ]; do batch=$((batch + 1)); done
  shift
  exec "$real" --packages --receipt-out "$ATTN_RUST_TARGET_RECEIPTS/$daemon-$batch.json" "$@"
fi
exec "$real" "$@"
WRAPPER
}

provide() {
  bash scripts/lib/rust-build-store.sh provide "$1"
}

build_everything() {
  local recipe path
  bash scripts/build-libghostty-vt.sh || return 1
  for recipe in rust-attnd rust-backend-driver rust-bridge-driver attn attn-pty-host attn-module-check; do
    grep -q "$recipe" scripts/lib/rust-build-store.sh || continue
    path="$(provide "$recipe")" || return 1
    echo "$recipe $path"
  done
  bash scripts/build-attnd-linked.sh &&
    bash scripts/lib/rust-build-store.sh provide-variants pty-host/test-variants
}

compile() {
  local step="$1" path
  case "$step" in
    build | test) build_everything ;;
    compare)
      build_everything &&
        (cd rust && cargo build --locked --release -p attn-rt --example answer_store &&
          cargo build --locked --release -p attn-store --example answer_calls &&
          cargo build --locked --release -p attn-network --example cloudlink_home)
      ;;
    attnd)
      path="$(provide rust-attnd)" || return 1
      echo "rust-train-attnd $path"
      ;;
    clippy) make check-rust ;;
  esac
}

run() {
  local step="$1" commit="$2"
  case "$step" in
    compare) bash scripts/enginecompare-made-up.sh ;;
    test)
      local receipts="$3" list="$4" missing=0 package name mark
      shift 4
      if [ "$list" != - ]; then
        : >scripts/rust-target-tests
        while read -r package name mark; do
          if grep -qE "^func $name\(" "$package"/*_test.go 2>/dev/null; then
            echo "$package $name $mark" >>scripts/rust-target-tests
          else
            echo "rust-train: there is no test $name in $package at this commit" >&2
            missing=1
          fi
        done < <(base64 -d <<<"$list")
      fi
      mkdir -p "$root/receipts/$receipts" && rm -f "$root/receipts/$receipts"/*.json
      ATTN_RUST_TARGET_RECEIPTS="$root/receipts/$receipts" bash scripts/rust-target-tests.sh "$@" || return
      return "$missing"
      ;;
  esac
}

# A lane's target folders grow to 21 GB (2026-12-25), on a disk of 193 GB that landings share: 40 GB stay free
# for them, and a compile may add 10.
room_wanted_gb=50
idle_lane_minutes=60
idle_store_minutes=120
# A test run that is killed leaves its folders in /tmp, 55 GB of them by 2026-12-25. Longer than a test run lives.
dead_test_minutes=45

free_gb() {
  df --output=avail -BG "$root" | tail -1 | tr -dc 0-9
}

make_room() {
  local dir spare
  find /tmp -maxdepth 1 -type d -user "$(id -un)" -mmin "+$dead_test_minutes" \( -name 'attn-test-process-*' -o -name 'attn-w-*' -o -name 'attn-rust-target-tests.*' -o -name 'attn-go-test.*' \) | while read -r dir; do
    grep -qsaF -- "$dir" /proc/[0-9]*/environ /proc/[0-9]*/cmdline || rm -rf "$dir"
  done
  find "$root/lanes" -mindepth 1 -maxdepth 1 -type d -mmin "+$idle_lane_minutes" ! -name "$lane" | while read -r dir; do
    flock -n "$dir.lock" git -C "$root/source" worktree remove --force "$dir"
  done
  [ "$(free_gb)" -ge "$room_wanted_gb" ] ||
    find "$root/cache/attn/rust-builds" -mindepth 2 -maxdepth 2 -type d -mmin "+$idle_store_minutes" -exec rm -rf {} +
  for spare in first none; do
    while read -r dir; do
      dir="${dir%/}"
      [ "$(free_gb)" -lt "$room_wanted_gb" ] || return 0
      if [ "$spare" = first ] && [ -e "$dir.first" ]; then continue; fi
      flock -n "$dir.lock" rm -rf "$dir/rust/target"
    done < <(ls -1dtr "$root"/lanes/*/ 2>/dev/null)
  done
  [ "$(free_gb)" -ge "$room_wanted_gb" ] ||
    echo "rust-train: only $(free_gb) GB are free on the runner and no idle lane has a target folder to give up" >&2
}

if [ "${1:-}" = --inside ]; then
  phase="$2" lane="$3"
  shift 3
  echo 500 >/proc/self/oom_score_adj
  export PATH="$HOME/.local/share/attn-linux-tools/go-1.27.1/bin:$HOME/.local/bin:$HOME/.bun/bin:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
  export CARGO_HOME="$root/cargo-home" XDG_CACHE_HOME="$root/cache" GOCACHE="$root/go/cache" GOMODCACHE="$root/go/mod" GOPATH="$root/go/path"
  export LANG=C.UTF-8 GOTOOLCHAIN=local ATTN_RUST_ATTND_PROFILE=debug
  # ./internal/daemon alone: 686s to 1287s here (2026-12-25), past test-go.sh's 1200s on a full machine.
  export ATTN_GO_TEST_TIMEOUT=2400s
  cd "$root/lanes/$lane" || exit 255
  SECONDS=0
  case "$phase" in
    checkout)
      git checkout -q --force --detach "$2" && git clean -qfd || exit 255
      use_the_scripts_of_this_tool || { echo 'rust-train: the test scripts of this tool do not merge into this commit' >&2; exit 255; }
      exit 0
      ;;
    compile) compile "$@" ;;
    run) run "$@" ;;
  esac
  status=$?
  group="/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)"
  if [ "$status" != 0 ] && { grep -q '^oom_kill [1-9]' "$group/memory.events" || [ "$(free_gb)" -lt 1 ]; }; then
    echo "rust-train: the runner ran out of memory or disk, so this $phase says nothing about the commit" >&2
    status=255
  fi
  peak="$(cat "$group/memory.peak" 2>/dev/null)"
  echo "rust-train: $phase of $1 ${2:0:10} exited $status after ${SECONDS}s, peak memory $((${peak:-0} >> 20)) MiB with its page cache" >&2
  exit "$status"
fi

level="$1" lane="$2"
shift 2
job=("$@")

case "$level" in
  first) above=() ;;
  later) above=(first) ;;
  judge) above=(first later) ;;
  *) echo "rust-train: no level $level" >&2; exit 2 ;;
esac

held() {
  local file
  for file in "$@"; do
    if [ -e "$file" ] && grep -q ":$(stat -c %i "$file") " /proc/locks; then return 0; fi
  done
  return 1
}

wait_for() { "$@" & wait $!; }

unit=""
units=0
stop_unit() {
  [ -n "$unit" ] || return 0
  systemctl --user stop "$unit.scope" 2>/dev/null
  systemctl --user reset-failed "$unit.scope" 2>/dev/null
  unit=""
}

mkdir -p "$root/lanes"
exec 6<&0
{ cat <&6 >/dev/null; kill -TERM $$; } >/dev/null 2>&1 &
caller=$!
trap 'stop_unit; kill "$caller" 2>/dev/null' EXIT
trap 'exit 143' TERM HUP INT

exec 4>"$root/lanes/$lane.lock"
flock -n 4 || { echo "rust-train: another job of $lane runs; waiting for it" >&2; wait_for flock 4; }

make_room
[ "$level" != first ] || touch "$root/lanes/$lane.first"
if [ ! -d "$root/lanes/$lane" ]; then
  git -C "$root/source" worktree add -q --detach "$root/lanes/$lane" "${job[1]}" || exit 255
fi
touch "$root/lanes/$lane"

take_one() {
  local told="" pair fd wanted="${1#*:}" ahead=()
  wanted="${wanted%.*}"
  for pair in ${above[@]+"${above[@]}"}; do ahead+=("$root/waiting.$pair.${wanted}"); done
  exec 7>"$root/waiting.$level.$wanted"
  flock -s 7
  while :; do
    if held ${ahead[@]+"${ahead[@]}"}; then
      [ -n "$told" ] || echo 'rust-train: a job that goes first waits; waiting behind it' >&2
    else
      for pair in "$@"; do
        fd="${pair%%:*}"
        eval "exec $fd>\"\$root/${pair#*:}\""
        if flock -n "$fd"; then
          flock -u 7
          return 0
        fi
      done
      [ -n "$told" ] || echo "rust-train: waiting for a ${wanted} place" >&2
    fi
    told=1
    wait_for sleep 2
  done
}

capped=unknown
mind_the_landing() {
  local landing=""
  ! held "$landing_turns"/*.turn || landing=1
  [ "$landing" != "$capped" ] || return 0
  capped="$landing"
  if [ -n "$landing" ]; then
    systemctl --user set-property --runtime "$slice" "CPUQuota=$landing_cpu_quota" "MemoryHigh=$landing_memory_high" "MemoryMax=$landing_memory_max"
  else
    systemctl --user set-property --runtime "$slice" CPUQuota= MemoryHigh=infinity MemoryMax=infinity
  fi
}

run_phase() {
  local phase="$1" step status
  shift
  units=$((units + 1))
  unit="rust-train-$$-$units"
  systemd-run --user --scope --quiet --unit="$unit" --slice="$slice" -p OOMPolicy=continue "$@" -- \
    bash -c "$BASH_EXECUTION_STRING" rust-train-guest --inside "$phase" "$lane" "${job[@]}" </dev/null 3>&- 4>&- 5>&- 7>&- 8>&- 9>&- &
  step=$!
  while kill -0 "$step" 2>/dev/null; do
    mind_the_landing
    wait_for sleep 2
  done
  wait "$step"
  status=$?
  stop_unit
  return "$status"
}

one_round() {
  local step="${job[0]}" build=(-p "MemoryMax=$build_memory_max") test=(-p "MemoryMax=$run_memory_max" -p "CPUQuota=$run_cpu_quota")
  run_phase checkout "${build[@]}" || return
  take_one 8:debug.lock
  make_room
  run_phase compile "${build[@]}"
  local status=$?
  if [ "$status" = 255 ]; then
    echo 'rust-train: compiling again, with no test running' >&2
    take_one 5:slot.1
    take_one 3:slot.2
    take_one 9:slot.3
    run_phase compile "${build[@]}"
    status=$?
    exec 3>&- 5>&- 9>&-
  fi
  [ "$status" = 0 ] || return "$status"
  exec 8>&-
  case "$step" in
    test | compare)
      if [ "$level" = judge ]; then take_one 9:slot.3; else take_one 9:slot.1 9:slot.2 9:slot.3; fi
      run_phase run "${test[@]}" || return
      ;;
  esac
}

one_round
