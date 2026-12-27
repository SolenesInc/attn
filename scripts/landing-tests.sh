#!/usr/bin/env bash
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
source scripts/lib/gate-steps.sh

list=scripts/landing-tests
groups="$(awk '$1 == "group" { print $2 }' "$list")"
usage="usage: scripts/landing-tests.sh [--no-go-vet] [--rust-crates '<crate>...'] [--app-crates '<crate>...'] <group>... | --unit '<unit>'...; groups: $(paste -sd' ' - <<<"$groups")"
cargo_unit_shape="'cargo .', 'cargo rust/attnd-linked', 'cargo rust', 'cargo <package> --lib', 'cargo <package> --doc' or 'cargo <package> --test|--bin <name>'"
go_vet_options=()
rust_tests=--workspace
app_tests=--workspace
tests_of_crates() {
  local crate args=""
  for crate in $1; do args+=" -p $crate"; done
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
      go:3:* | cargo:2:. | cargo:2:rust/attnd-linked | cargo:2:rust | cargo:3:--lib | cargo:3:--doc | cargo:4:--test | cargo:4:--bin) entries+="${fields[*]}"$'\n' ;;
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
  ' "$list")"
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
runs_with_its_suite() {
  local suite="$cargo_suite" crate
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
  case "$unit" in "$cargo_suite" | 'cargo rust') case "$(cargo_test_args "$unit")" in --workspace) echo "$unit" ;; esac ;; esac
done <<<"$entries")"
the_gate_runs_this="${ATTN_LAND_STEPS:-}"
if [ -n "$whole_workspaces" ] && [ -z "$the_gate_runs_this" ]; then
  scripts/refuse-full-list "scripts/landing-tests.sh for a whole workspace" "(cd rust && cargo test --locked -p <crate> <test name>)" "(cd native && cargo test --locked -p <crate> <test name>)"
fi

work="$(mktemp -d "${TMPDIR:-/tmp}/attn-landing-tests.XXXXXX")"
trap 'rm -rf "$work"' EXIT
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

# ./cmd/attnd's stack tests wait on real processes, one after another in one test
# binary: 20s of a go test step that used 19 CPU-s (2026-11-04). Each shard links
# its own binary, under 1.9 CPU-s. Five keep today's two slowest tests apart.
# Go shares no vet in flight. Vetting in the first shard alone, which has tests
# whenever any shard does, cost a prompt-only land 7 CPU-s; in all five, 16
# (2026-11-05).
stack_test_package=./cmd/attnd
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
add_go_run go "$(awk '$2 != "'"$stack_test_package"'"' <<<"$go_entries")"
for ((shard = 0; shard < stack_test_shards; shard++)); do
  add_go_run "go-stack-$shard" "$(awk -v shards="$stack_test_shards" -v shard="$shard" '$2 == "'"$stack_test_package"'" && seen++ % shards == shard' <<<"$go_entries")"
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
awk '$1 == "cargo" { print NR, $0 }' <<<"$entries" >"$work/cargo-units"
run_cargo_units() {
  local run unit args capture_options status workspace
  while read -r run unit; do
    workspace="$(cargo_workspace "$unit")"
    read -r -a args <<<"$(cargo_test_args "$unit")"
    capture_options=()
    if [ "$unit" = 'cargo rust' ]; then capture_options=(--side-by-side); fi
    if ! is_cargo_suite "$unit"; then capture_options=(--unit "$unit"); fi
    echo "landing tests: cargo test ${args[*]} (in $workspace/)"
    status=0
    if [[ "$unit" != *' --doc' ]]; then
      (cd "$workspace" && timed_step "$unit build" cargo test --no-run "${args[@]}") >"$work/cargo-$run.log" 2>&1 || status=$?
    fi
    (cd "$workspace" && timed_step "$unit run" go tool test-history capture cargo ${capture_options[@]+"${capture_options[@]}"} --receipt-out "$work/cargo-$run.json" -- --no-fail-fast "${args[@]}") >>"$work/cargo-$run.log" 2>&1 || status=$?
    echo "$status" >"$work/cargo-$run.status"
  done <"$work/cargo-units"
}
settle_cargo_units() {
  local run unit workspace
  while read -r run unit; do
    workspace="$(cargo_workspace "$unit")"
    if ! summarize "$work/cargo-$run.json" "$(cat "$work/cargo-$run.status")" "$unit"; then
      failed=1
      cat "$work/cargo-$run.log" >&2
      awk -v suite="$unit" -v workspace="$workspace" -v suite_args="$(cargo_test_args "$unit")" '$1 != "PASS" && $1 != "SKIP" {
        if ($2 " " $3 == suite) {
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
if [ -n "$cargo_entries" ]; then
  run_cargo_units >"$work/cargo.log" 2>&1 &
fi

if [ -n "$go_entries" ]; then
  go_packages=()
  while IFS= read -r package; do go_packages+=("$package"); done < <(awk '!seen[$2]++ { print $2 }' <<<"$go_entries")
  timed_step "go test binaries" ./scripts/test-go.sh --provide-test-binaries "$work/test-binaries" "${go_packages[@]}" -- \
    -run "^($(awk '!seen[$3]++ { print $3 }' <<<"$go_entries" | paste -sd'|' -))\$" "${go_packages[@]}"
  { read -r ATTN_E2E_BIN; read -r ATTN_FAKEAGENT_BIN; read -r ATTN_TEST_PTY_HOST; read -r ATTN_NATIVE_APP_BIN; read -r ATTN_TEST_PTY_HOST_VARIANTS; read -r ATTN_MODULE_CHECK_BIN; } <"$work/test-binaries"
  export ATTN_E2E_BIN ATTN_FAKEAGENT_BIN ATTN_TEST_PTY_HOST ATTN_NATIVE_APP_BIN
  [ -z "$ATTN_TEST_PTY_HOST_VARIANTS" ] || export ATTN_TEST_PTY_HOST_VARIANTS
  [ -z "$ATTN_MODULE_CHECK_BIN" ] || export ATTN_MODULE_CHECK_BIN
fi

if [ "${#go_run_names[@]}" -gt 0 ]; then timed_step "go tests" run_all_go_units; fi
settle_all_go_units

if [ -n "$cargo_entries" ]; then
  wait
  cat "$work/cargo.log"
  settle_cargo_units
fi

echo
echo "landing tests ($requested):"
sed 's/^/  /' "$summary"
if [ "$failed" -ne 0 ]; then
  sed 's/^/  /' "$work/reruns" >&2
  echo "landing tests failed" >&2
  exit 1
fi
