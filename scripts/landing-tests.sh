#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
source scripts/lib/gate-steps.sh
source scripts/lib/gate-clone.sh
source scripts/lib/kiln.sh
source scripts/lib/testworld-programs.sh

use_kiln=""
if kiln_is_configured; then
  use_kiln=1
  kiln_enable_for_landing
fi

# A test that waits for something that never comes ends only here: d38b46fff3 took a gate 22 minutes, 20 of them for one test.
# go test counts the limit for all tests that a batch runs of one package. Of 809 passing batches at commits that ai-sandbox gated, the longest took 315 s.
# One test alone has passed there after 394 s (2026-12-28).
export ATTN_GO_TEST_TIMEOUT="${ATTN_GO_TEST_TIMEOUT:-600s}"

list=scripts/landing-tests
groups="$(awk '$1 == "group" { print $2 }' "$list")"
usage="usage: scripts/landing-tests.sh [--no-go-vet] [--go-after <lock file>] [--rust-crates '<crate>...'] [--app-crates '<crate>...'] [--wire-as-linux-since <commit>] <group>... | --unit '<unit>'...; groups: $(paste -sd' ' - <<<"$groups")"
world_target='cargo attn-testworld --test wire'
cargo_unit_shape="'cargo .', 'cargo rust/attnd-linked', 'cargo rust', 'cargo <package> --lib', 'cargo <package> --doc', 'cargo <package> --test|--bin <name>' or '$world_target <test>'"
go_vet_options=()
# The tests of attn-testworld start programs that only their own units provide.
rust_tests='--workspace --exclude attn-testworld'
app_tests=--workspace
wire_as_linux_since=""
go_after=""
tests_of_crates() {
  local crate args=""
  for crate in $1; do [ "$crate" = attn-testworld ] || args+=" -p $crate"; done
  echo "$args"
}
while :; do
  case "${1:-}" in
    --no-go-vet) go_vet_options=(-vet=off); shift ;;
    --rust-crates | --app-crates)
      [ "$#" -ge 2 ] || { echo "$usage" >&2; exit 2; }
      if [ "$1" = --rust-crates ]; then rust_tests="$(tests_of_crates "$2")"; else app_tests="$(tests_of_crates "$2")"; fi
      shift 2
      ;;
    --go-after)
      [ "$#" -ge 2 ] || { echo "$usage" >&2; exit 2; }
      go_after="$2"
      shift 2
      ;;
    --wire-as-linux-since)
      [ "$#" -ge 2 ] || { echo "$usage" >&2; exit 2; }
      wire_as_linux_since="$2"
      shift 2
      ;;
    *) break ;;
  esac
done
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }
requested="$*"

if [ "$1" = --unit ]; then
  entries=""
  while [ "$#" -gt 0 ]; do
    [ "$1" = --unit ] && [ "$#" -ge 2 ] || { echo "$usage" >&2; exit 2; }
    read -r -a fields <<<"$2"
    case "${fields[0]}:${#fields[@]}:${fields[2]-${fields[1]-}}" in
      go:3:* | cargo:2:. | cargo:2:rust/attnd-linked | cargo:2:rust | cargo:3:--lib | cargo:3:--doc | cargo:4:--test | cargo:4:--bin | cargo:5:--test) entries+="${fields[*]}"$'\n' ;;
      *) echo "landing tests: $2 is not a unit; units are 'go <package> <TestName>', $cargo_unit_shape" >&2; exit 2 ;;
    esac
    shift 2
  done
  entries="$(awk '!seen[$0]++' <<<"$entries")"
  requested="$(grep -c . <<<"$entries") units"
else
  for group in "$@"; do
    grep -qxF -- "$group" <<<"$groups" || { echo "landing tests: no group $group in $list; groups: $(paste -sd' ' - <<<"$groups")" >&2; exit 2; }
  done
  entries="$(awk -v wanted=" $* " '
    $1 == "group" { selected = index(wanted, " " $2 " ") > 0; next }
    selected && ($1 == "go" || $1 == "cargo") && !seen[$0]++ { print }
  ' "$list" | while read -r runner package name; do
    case "$runner $name" in
      ('go '*'*') git grep -hoE "^func ${name%\*}[A-Za-z0-9_]*" -- ":(glob)${package#./}/*_test.go" | sed "s#^func #go $package #" || echo "$runner $package $name" ;;
      (*) echo "$runner $package${name:+ $name}" ;;
    esac
  done)"
fi

cargo_suite="cargo ."
cargo_suites="$cargo_suite"$'\ncargo rust/attnd-linked\ncargo rust'
is_cargo_suite() { grep -qxF -- "$1" <<<"$cargo_suites"; }
cargo_workspace() {
  local crate
  if [ "$1" = "$cargo_suite" ]; then echo native; return; fi
  if is_cargo_suite "$1"; then echo "${1#cargo }"; return; fi
  read -r _ crate _ <<<"$1"
  if [ -f "rust/$crate/Cargo.toml" ]; then echo rust; else echo native; fi
}
cargo_test_args() {
  case "$1" in
    "$cargo_suite") echo "$app_tests" ;;
    'cargo rust') echo "$rust_tests" ;;
    *) if is_cargo_suite "$1"; then echo --workspace; else echo "-p ${1#cargo }"; fi ;;
  esac
}
is_world_test() { [[ "$1" == "$world_target "* ]]; }
runs_with_its_suite() {
  local suite="$cargo_suite" crate
  ! is_world_test "$1" || return 1
  if [ "$(cargo_workspace "$1")" = rust ]; then suite='cargo rust'; fi
  grep -qxF -- "$suite" <<<"$entries" || return 1
  read -r _ crate _ <<<"$1"
  case "$(cargo_test_args "$suite") " in *--workspace* | *" -p $crate "*) ;; *) return 1 ;; esac
}
entries="$(while IFS= read -r unit; do
  case "$unit" in
    ("$cargo_suite") [ -n "$app_tests" ] || continue ;;
    ('cargo rust') [ -n "$rust_tests" ] || continue ;;
    ('cargo '*) is_cargo_suite "$unit" || ! runs_with_its_suite "$unit" || continue ;;
  esac
  echo "$unit"
done <<<"$entries")"

whole_workspaces="$(while IFS= read -r unit; do
  case "$unit" in ("$cargo_suite" | 'cargo rust') case "$(cargo_test_args "$unit")" in (--workspace*) echo "$unit" ;; esac ;; esac
done <<<"$entries")"
the_gate_runs_this="${ATTN_LAND_STEPS:-}"
if [ -n "$whole_workspaces" ] && [ -z "$the_gate_runs_this" ]; then
  scripts/refuse-full-list "scripts/landing-tests.sh for a whole workspace" "(cd rust && cargo test --locked -p <crate> <test name>)" "(cd native && cargo test --locked -p <crate> <test name>)"
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/attn-landing-tests.XXXXXX")"
# Each job has a process group of its own, so a run that ends early stops all of it. Left running, it would keep the lock
# of its clone and the next gate would wait for it.
jobs=()
start_job() {
  local log="$work/$1.log"
  shift
  set -m
  "$@" </dev/null >"$log" 2>&1 &
  set +m
  jobs+=("$! $log")
}
stop_the_jobs() {
  local job
  for job in ${jobs[@]+"${jobs[@]}"}; do
    kill -TERM -- "-${job%% *}" 2>/dev/null || true
    wait "${job%% *}" 2>/dev/null || true
  done
}
settle_the_jobs() {
  local job
  while [ "${#jobs[@]}" -gt 0 ]; do
    job="${jobs[0]}"
    wait "${job%% *}" || failed=1
    jobs=("${jobs[@]:1}")
    cat "${job#* }"
  done
}
trap 'stop_the_jobs; rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP
summary="$work/summary"
: >"$summary"
: >"$work/reruns"
failed=0

summarize() {
  local receipt="$1" status="$2" lines="$work/lines" unit
  shift 2
  if [ -f "$receipt" ]; then
    go tool test-history summary "$receipt" >"$lines" || status=1
  else
    for unit in "$@"; do echo "MISSING $unit - the run sealed no receipt"; done >"$lines"
    status=1
  fi
  awk '$1 != "PASS" && $1 != "SKIP"' "$lines" >"$work/unsettled"
  if is_cargo_suite "$*"; then
    cat "$work/unsettled" >>"$summary"
    passed="$(awk '$1 == "PASS"' "$lines" | wc -l | tr -d ' ')"
    if [ "$passed" -eq 0 ]; then
      echo "MISSING $* - the run reported nothing that passed" | tee -a "$summary" >>"$work/unsettled"
    else
      echo "PASS $*: $passed test targets" >>"$summary"
    fi
  else
    cat "$lines" >>"$summary"
  fi
  [ "$status" -eq 0 ] && [ ! -s "$work/unsettled" ]
}

# The tests of these packages wait on real processes, one after another in one test
# binary: 20s of a go test step that used 19 CPU-s (2026-11-04). Each shard links
# its own binaries, under 1.9 CPU-s each. In five shards the 40 tests of the group
# modules took 36 and 40s, in one process 79 and 108s (2026-12-27, load 23 to 36).
# Go shares no vet in flight. Vetting in the first shard alone, which has tests
# whenever any shard does, cost a prompt-only land 7 CPU-s; in all five, 16
# (2026-11-05).
stack_test_packages='^[.]/(cmd/attnd|internal/daemon)$'
stack_test_shards=5

run_go_units() {
  local name="$1" go_entries="$2" status=0 package unit
  shift 2
  local packages=() unit_options=() run_regex vet_options=(${go_vet_options[@]+"${go_vet_options[@]}"})
  case "$name" in go-stack-[!0]*) vet_options=(-vet=off) ;; esac
  while IFS= read -r package; do packages+=("$package"); done < <(awk '!seen[$2]++ { print $2 }' <<<"$go_entries")
  while IFS= read -r unit; do unit_options+=(--unit "$unit"); done <<<"$go_entries"
  run_regex="^($(awk '!seen[$3]++ { print $3 }' <<<"$go_entries" | paste -sd'|' -))\$"
  echo "landing tests: go test${*:+ $*} -run '$run_regex' ${packages[*]}"
  ./scripts/test-go.sh --packages "${unit_options[@]}" --receipt-out "$work/$name.json" \
    ${vet_options[@]+"${vet_options[@]}"} "$@" -run "$run_regex" "${packages[@]}" >"$work/$name.log" 2>&1 || status=$?
  echo "$status" >"$work/$name.status"
}

settle_go_units() {
  local name="$1" go_entries="$2" unit units=()
  while IFS= read -r unit; do units+=("$unit"); done <<<"$go_entries"
  if ! summarize "$work/$name.json" "$(cat "$work/$name.status")" "${units[@]}"; then
    cat "$work/$name.log" >&2
    failed=1
    awk '$1 != "PASS" && $1 != "SKIP" {
      print "repro: ./scripts/test-go.sh --packages -count=10 -race -run '\''^" $4 "$'\'' " $3
      print "history: go tool test-history explain --test '\''" $2 " " $3 " " $4 "'\''"
    }' "$work/lines" >>"$work/reruns"
  fi
}

go_entries="$(awk '$1 == "go"' <<<"$entries")"
go_run_names=()
add_go_run() {
  if [ -n "$2" ]; then
    go_run_names+=("$1")
    printf '%s\n' "$2" >"$work/$1.units"
  fi
}
add_go_run go "$(awk -v stack="$stack_test_packages" '$2 !~ stack' <<<"$go_entries")"
for ((shard = 0; shard < stack_test_shards; shard++)); do
  add_go_run "go-stack-$shard" "$(awk -v stack="$stack_test_packages" -v shards="$stack_test_shards" -v shard="$shard" '$2 ~ stack && seen++ % shards == shard' <<<"$go_entries")"
done
run_all_go_units() {
  local name runs=()
  for name in ${go_run_names[@]+"${go_run_names[@]}"}; do
    run_go_units "$name" "$(cat "$work/$name.units")" &
    runs+=("$!")
  done
  wait "${runs[@]}"
}
settle_all_go_units() {
  local name
  for name in ${go_run_names[@]+"${go_run_names[@]}"}; do settle_go_units "$name" "$(cat "$work/$name.units")"; done
}

cargo_entries="$(awk '$1 == "cargo"' <<<"$entries")"
# One run of the target takes all of its tests.
awk -v world="$world_target" '
  index($0, world " ") == 1 { if (!met++) print NR, world; next }
  $1 == "cargo" { print NR, $0 }
' <<<"$entries" >"$work/cargo-units"
world_units=()
world_tests=()
while IFS= read -r unit; do
  if is_world_test "$unit"; then
    world_units+=("$unit")
    world_tests+=("${unit#"$world_target "}")
  fi
done <<<"$entries"
the_tests_start_attnd() { [ -n "$go_entries" ] || [ "${#world_units[@]}" -gt 0 ]; }
# The gate builds and runs the tests of rust/ and of native/ in the machine's clones for them. By hand they run in this
# worktree. The app has a clone of its own, so that a daemon landing does not wait while the app's tests run.
workspace_in_the_clone=""
clone_variables=()
enter_the_clone_for_tests_of() {
  local variables="" variable
  if [ -n "$use_kiln" ]; then
    scripts/build-libghostty-vt.sh
    export ATTN_TEST_HISTORY_DIR="${ATTN_TEST_HISTORY_DIR:-$(git rev-parse --path-format=absolute --git-common-dir)/attn-test-history}"
    return 0
  fi
  [ "$workspace_in_the_clone" != "$1" ] || return 0
  case "$1" in
    rust) enter_gate_clone tests ;;
    native) enter_gate_clone app-tests ;;
    *) return 0 ;;
  esac
  # Git ignores this library, and the app and the PTY host that some Rust tests start need it.
  in_gate_clone . scripts/build-libghostty-vt.sh
  workspace_in_the_clone="$1"
  # With other variables than attnd's own build has, Cargo would build attnd again for its tests, and again for the next gate.
  clone_variables=()
  [ "$1" != rust ] || variables="$(cd "$gate_clone" && bash scripts/lib/rust-build-store.sh build-env rust-attnd 8>&- 9>&-)"
  while IFS= read -r variable; do [ -z "$variable" ] || clone_variables+=("$variable"); done <<<"$variables"
  # The clone is no place for receipts: they stay with this repository, from where they upload.
  export ATTN_TEST_HISTORY_DIR="${ATTN_TEST_HISTORY_DIR:-$(git rev-parse --path-format=absolute --git-common-dir)/attn-test-history}"
}
leave_the_clone() {
  [ -z "$workspace_in_the_clone" ] || exec 9>&-
  workspace_in_the_clone=""
}

builds_in_the_clone() { [ "$1" = "$workspace_in_the_clone" ]; }

in_workspace() {
  local workspace="$1"
  shift
  if builds_in_the_clone "$workspace"; then
    in_gate_clone "$workspace" env ${clone_variables[@]+"${clone_variables[@]}"} "$@"
  elif [ "$workspace" = native ] && [ -n "$use_kiln" ]; then
    (cd "$workspace" && RUST_MIN_STACK="${RUST_MIN_STACK:-8388608}" "$@" 9>&-)
  else
    (cd "$workspace" && "$@" 9>&-)
  fi
}

# In the worktree these start from nothing in every gate: 288 crates and 46 s for the two drivers on an idle oma (2026-12-27).
build_the_programs_of_go_tests() {
  local build=(cargo build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver)
  local drivers_wanted="" profile="${ATTN_RUST_CLI_PROFILE:-debug}"
  ! grep -qE '^[^ ]+ [^ ]*internal/(bridge|ptybackend) ' <<<"$go_entries" || drivers_wanted=1
  [ -n "$drivers_wanted" ] || [ ! -f "$(ATTN_RUST_CLI_PROFILE="$profile" bash scripts/lib/rust-build-store.sh entry attn)/attn" ] || return 0
  if [ -n "$use_kiln" ]; then
    timed_step "attn for the Go tests" env ATTN_RUST_CLI_PROFILE="$profile" bash scripts/lib/rust-build-store.sh provide attn
    if [ -n "$drivers_wanted" ]; then
      timed_step "Rust drivers for the Go tests" in_workspace rust "${build[@]}"
      cp "rust/target/debug/examples/backend_driver" "rust/target/debug/examples/bridge_driver" "$work/"
      export ATTN_TERMINALS_DRIVER="$work/backend_driver" ATTN_LINKS_DRIVER="$work/bridge_driver"
    fi
    return 0
  fi
  [ "$workspace_in_the_clone" = rust ] || enter_the_clone_for_tests_of rust
  take_the_rust_build_turn
  timed_step "attn for the Go tests" in_gate_clone . env ATTN_RUST_CLI_PROFILE="$profile" bash scripts/lib/rust-build-store.sh provide attn
  if [ -n "$drivers_wanted" ]; then
    timed_step "Rust drivers for the Go tests" in_workspace rust "${build[@]}"
    cp "$gate_clone/rust/target/debug/examples/backend_driver" "$gate_clone/rust/target/debug/examples/bridge_driver" "$work/"
    export ATTN_TERMINALS_DRIVER="$work/backend_driver" ATTN_LINKS_DRIVER="$work/bridge_driver"
  fi
  end_the_rust_build_turn
}

store_the_debug_attnd() {
  local profile="${ATTN_RUST_ATTND_PROFILE:-debug}" tests_too=""
  if grep -qxF 'cargo rust' <<<"$entries"; then tests_too="$rust_tests"; fi
  [ ! -f "$(ATTN_RUST_ATTND_PROFILE="$profile" bash scripts/lib/rust-build-store.sh entry rust-attnd)/attnd" ] || return 0
  if [ -n "$use_kiln" ]; then
    timed_step "attnd for the Go tests" env ATTN_RUST_ATTND_PROFILE="$profile" bash scripts/lib/rust-build-store.sh provide rust-attnd
    return 0
  fi
  enter_the_clone_for_tests_of rust
  take_the_rust_build_turn
  timed_step "attnd for the Go tests" in_gate_clone . env ATTN_RUST_ATTND_PROFILE="$profile" ATTN_RUST_TESTS_TOO="$tests_too" bash scripts/lib/rust-build-store.sh provide rust-attnd
  end_the_rust_build_turn
}

# The programs of native/ that the selected Go tests start and this machine's store lacks, by the tests that start them in
# scripts/test-go.sh. From nothing in a worktree attn-module-check alone took a gate 268 s (ai-sandbox, 2026-12-27).
native_programs_to_build() {
  local program tests profile="${ATTN_RUST_APP_PROFILE:-debug}"
  while read -r program tests; do
    grep -qE "^[^ ]+ [^ ]+ $tests" <<<"$go_entries" || continue
    # The entry of the app cannot be named before the worktree has libghostty-vt. Then the clone builds it or finds it stored.
    [ -f "$(ATTN_RUST_APP_PROFILE="$profile" bash scripts/lib/rust-build-store.sh entry "$program" 2>/dev/null)/$program" ] || echo "$program"
  done <<<$'attn-module-check TestModules\nattn-app TestTheNativeApp'
}
native_programs=""
native_programs_lock="$work/native-programs.lock"
# File descriptor 7 holds the lock on the programs. Closing it, as the end of this job does too, lets the Go tests go on.
run_the_job_of_the_app() {
  local program profile="${ATTN_RUST_APP_PROFILE:-debug}"
  if [ -n "$native_programs" ]; then
    if [ -n "$use_kiln" ]; then
      scripts/build-libghostty-vt.sh 7>&-
      for program in $native_programs; do
        timed_step "$program for the Go tests" env ATTN_RUST_APP_PROFILE="$profile" bash scripts/lib/rust-build-store.sh provide "$program" 7>&-
      done
    else
      enter_the_clone_for_tests_of native 7>&-
      take_the_rust_build_turn
      for program in $native_programs; do
        timed_step "$program for the Go tests" in_gate_clone . env ATTN_RUST_APP_PROFILE="$profile" bash scripts/lib/rust-build-store.sh provide "$program" 7>&-
      done
      end_the_rust_build_turn
    fi
  fi
  exec 7>&-
  run_cargo_tests_in native
}
wait_until_free() {
  exec 7>"$1"
  lock_fd 7
  exec 7>&-
}
wait_until_go_may_start() { [ -z "$go_after" ] || timed_step "wait for compile-go" wait_until_free "$go_after"; }

run_cargo_units_of() {
  local workspace="$1" run unit args capture_options targets chosen test status
  while read -r run unit; do
    [ "$(cargo_workspace "$unit")" = "$workspace" ] || continue
    read -r -a args <<<"$(cargo_test_args "$unit")"
    capture_options=()
    targets=()
    chosen=()
    if [ "$unit" = "$cargo_suite" ] || [ "$unit" = 'cargo rust' ]; then
      capture_options=(--side-by-side)
      targets=(--tests)
    fi
    if [ "$unit" = "$world_target" ]; then
      for test in "${world_units[@]}"; do capture_options+=(--unit "$test"); done
      chosen=(-- --exact "${world_tests[@]}")
    elif ! is_cargo_suite "$unit"; then
      capture_options=(--unit "$unit")
    fi
    echo "landing tests: cargo test ${args[*]} (in $workspace/)"
    status=0
    if [[ "$unit" != *' --doc' ]]; then
      if builds_in_the_clone "$workspace"; then take_the_rust_build_turn; fi
      timed_step "$unit build" in_workspace "$workspace" cargo test "${args[@]}" ${targets[@]+"${targets[@]}"} --no-run >"$work/cargo-$run.log" 2>&1 || status=$?
      if builds_in_the_clone "$workspace"; then end_the_rust_build_turn; fi
    fi
    if [ "$unit" = "$world_target" ]; then
      wait_until_go_may_start
      timed_step "programs of the testworld" provide_testworld_programs >>"$work/cargo-$run.log" 2>&1 9>&- || status=$?
    fi
    timed_step "$unit run" in_workspace "$workspace" go tool test-history capture cargo ${capture_options[@]+"${capture_options[@]}"} --receipt-out "$work/cargo-$run.json" -- --no-fail-fast "${args[@]}" ${chosen[@]+"${chosen[@]}"} >>"$work/cargo-$run.log" 2>&1 || status=$?
    echo "$status" >"$work/cargo-$run.status"
  done <"$work/cargo-units"
}
# Before the app's clone is left, because it holds the wire suite of this commit.
run_changed_wire_tests_as_linux() {
  local status=0
  timed_step native-wire-as-linux in_workspace native ../scripts/native-wire-as-linux "$wire_as_linux_since" || status=$?
  echo "$status" >"$work/wire-as-linux.status"
}
settle_changed_wire_tests_as_linux() {
  if [ "$(cat "$work/wire-as-linux.status" 2>/dev/null)" = 0 ]; then
    echo "PASS changed wire tests as Linux" >>"$summary"
  else
    failed=1
    echo "FAIL changed wire tests as Linux" >>"$summary"
    echo "repro: scripts/native-wire-as-linux $wire_as_linux_since" >>"$work/reruns"
  fi
}
settle_cargo_units() {
  local run unit workspace units
  while read -r run unit; do
    workspace="$(cargo_workspace "$unit")"
    units=("$unit")
    if [ "$unit" = "$world_target" ]; then units=("${world_units[@]}"); fi
    if ! summarize "$work/cargo-$run.json" "$(cat "$work/cargo-$run.status")" "${units[@]}"; then
      failed=1
      cat "$work/cargo-$run.log" >&2 || true
      awk -v suite="$unit" -v workspace="$workspace" -v suite_args="$(cargo_test_args "$unit")" -v world="$world_target" '$1 != "PASS" && $1 != "SKIP" {
        if (suite == world) {
          print "repro: scripts/testworld.sh --exact " $6
          print "history: go tool test-history explain --test '\''" world " " $6 "'\''"
        } else if ($2 " " $3 == suite) {
          print "repro: (cd " workspace " && cargo test " suite_args ")"
          print "history: go tool test-history explain --test '\''" suite "'\''"
        } else {
          args = "-p " $3 " " $4
          unit = $2 " " $3 " " $4
          if ($4 == "--test" || $4 == "--bin") {
            args = args " " $5
            unit = unit " " $5
          }
          print "repro: (cd " workspace " && cargo test " args ")"
          print "history: go tool test-history explain --test '\''" unit "'\''"
        }
      }' "$work/lines" >>"$work/reruns"
    fi
  done <"$work/cargo-units"
}
runs_tests_of() {
  local unit
  while read -r _ unit; do
    [ "$(cargo_workspace "$unit")" != "$1" ] || return 0
  done <"$work/cargo-units"
  return 1
}

run_cargo_tests_in() {
  local workspace
  for workspace in "$@"; do
    runs_tests_of "$workspace" || { leave_the_clone; continue; }
    if [ -n "$the_gate_runs_this" ]; then enter_the_clone_for_tests_of "$workspace"; fi
    run_cargo_units_of "$workspace"
    if [ "$workspace" = native ] && [ -n "$wire_as_linux_since" ]; then run_changed_wire_tests_as_linux; fi
    leave_the_clone
  done
}

# The app shares no build folder with the daemon and its tests start no attnd, so its job starts first, before this shell
# opens a lock that the job would inherit. Jobs and gates cannot wait for each other in a circle: each job holds one clone at
# most, takes the turn for building only after its clone, and gives the turn back without waiting for anything.
if [ -n "$the_gate_runs_this" ] && [ -n "$go_entries" ]; then native_programs="$(native_programs_to_build)"; fi
if [ -n "$native_programs" ]; then exec 7>"$native_programs_lock" && lock_fd 7; fi
if [ -n "$native_programs" ] || runs_tests_of native; then start_job app run_the_job_of_the_app; fi
exec 7>&-
if [ -n "$the_gate_runs_this" ] && the_tests_start_attnd; then
  store_the_debug_attnd
  build_the_programs_of_go_tests
fi
# This job inherits the clone in which the lines above built attnd.
if [ -n "$cargo_entries" ]; then start_job daemon run_cargo_tests_in rust rust/attnd-linked; fi
leave_the_clone

if [ -n "$go_entries" ]; then
  wait_until_go_may_start
  go_packages=()
  while IFS= read -r package; do go_packages+=("$package"); done < <(awk '!seen[$2]++ { print $2 }' <<<"$go_entries")
  if [ -n "$native_programs" ]; then timed_step "wait for the app's programs" wait_until_free "$native_programs_lock"; fi
  timed_step "go test binaries" ./scripts/test-go.sh --provide-test-binaries "$work/test-binaries" "${go_packages[@]}" -- \
    -run "^($(awk '!seen[$3]++ { print $3 }' <<<"$go_entries" | paste -sd'|' -))\$" "${go_packages[@]}"
  { read -r ATTN_E2E_BIN; read -r ATTN_FAKEAGENT_BIN; read -r ATTN_TEST_PTY_HOST; read -r ATTN_NATIVE_APP_BIN; read -r ATTN_TEST_PTY_HOST_VARIANTS; read -r ATTN_MODULE_CHECK_BIN; read -r ATTN_TERMINALS_DRIVER; read -r ATTN_LINKS_DRIVER; read -r ATTN_FAKE_PTY_HOST_BIN; } <"$work/test-binaries"
  export ATTN_E2E_BIN ATTN_FAKEAGENT_BIN ATTN_TEST_PTY_HOST ATTN_NATIVE_APP_BIN ATTN_FAKE_PTY_HOST_BIN
  [ -z "$ATTN_TEST_PTY_HOST_VARIANTS" ] || export ATTN_TEST_PTY_HOST_VARIANTS
  [ -z "$ATTN_MODULE_CHECK_BIN" ] || export ATTN_MODULE_CHECK_BIN
  [ -z "$ATTN_TERMINALS_DRIVER" ] || export ATTN_TERMINALS_DRIVER ATTN_LINKS_DRIVER
fi

if [ "${#go_run_names[@]}" -gt 0 ]; then timed_step "go tests" run_all_go_units; fi
settle_all_go_units

settle_the_jobs
settle_cargo_units
if [ -n "$wire_as_linux_since" ]; then settle_changed_wire_tests_as_linux; fi

echo
echo "landing tests ($requested):"
sed 's/^/  /' "$summary"
if [ "$failed" -ne 0 ]; then
  sed 's/^/  /' "$work/reruns" >&2
  echo "landing tests failed" >&2
  exit 1
fi
