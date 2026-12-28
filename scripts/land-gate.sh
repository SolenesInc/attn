#!/usr/bin/env bash
set -euo pipefail

usage="usage: scripts/land-gate.sh [--baseline]"
landing_tests=selected
[ "${ATTN_LAND_BASELINE:-}" = 1 ] && landing_tests=baseline
case "$*" in
  "") ;;
  --baseline) landing_tests=baseline ;;
  *) echo "$usage" >&2; exit 2 ;;
esac

source "$(dirname "${BASH_SOURCE[0]}")/lib/gate-steps.sh"
source "$(dirname "${BASH_SOURCE[0]}")/lib/check-rust-paths.sh"
source "$(dirname "${BASH_SOURCE[0]}")/lib/lock-fd.sh"
cd "$(git rev-parse --show-toplevel)"

CGO_CFLAGS="$(cat go-cgo-cflags)"
export CGO_CFLAGS
export MBX_INCREMENTAL=1 MBX_SHARE_OUT_DIR=0 MBX_SHARE_WORKSPACE_ROOT=0
# GOGC=400 cut staticcheck on internal/daemon from 19.4 to 15.3 CPU-s and added
# about 1 GiB to its peak of 1.2 GiB (2026-11-04).
export GOGC="${GOGC:-400}"

base="${LAND_BASE:-origin/main}"
native_paths='^native/|^internal/protocol/schema/|^cli/protocol/|^rust/attn-(livedoc|markdown|stamp)/|^internal/chromium/engine\.lock$'
paths_of_group() { awk -v group="$1" '$1 == "group" && $2 == group { print $3 }' scripts/landing-tests; }
rust_paths="$(paths_of_group rust)"
app_paths="$(paths_of_group native)"

script_test_words() {
  local files=("$1") seen=$'\n' i=0 file word path
  while [ "$i" -lt "${#files[@]}" ]; do
    file="${files[$i]}"
    i=$((i + 1))
    grep -oE '(^|[^A-Za-z0-9_])root/[A-Za-z0-9_./-]+' "$file" | sed -E 's#^.?root/#root/#; s#/+$##' || true
    for word in $(grep -oE '[A-Za-z0-9_.-]+' "$file" | sort -u); do
      echo "$word"
      for path in "scripts/$word" "scripts/lib/$word"; do
        case "$path" in *_test.sh) continue ;; esac
        [ -f "$path" ] || continue
        case "$seen" in *$'\n'"$path"$'\n'*) continue ;; esac
        seen+="$path"$'\n'
        files+=("$path")
      done
    done
  done
}

# One pass over all files: with a grep for each, a landing of 1,377 files spent 534 s here (2026-12-27).
files_that_a_script_test_covers() {
  script_test="$1" awk '
    NR == FNR { words[$0]; next }
    function covers(file, path) {
      if (file == ENVIRON["script_test"]) return 1
      if (file ~ /^scripts\//) {
        sub(/^scripts\//, "", file); sub(/^lib\//, "", file); sub(/\/.*/, "", file)
        return file in words
      }
      path = file
      while (!(("root/" path) in words)) if (!sub(/\/[^\/]*$/, "", path)) return 0
      return 1
    }
    covers($0)
  ' <(script_test_words "$1") - <<<"$2"
}

script_tests_for() {
  local script_test file covered_by covered=$'\n' uncovered="" selected=()
  compgen -G 'scripts/*_test.sh' >/dev/null || return 0
  for script_test in scripts/*_test.sh; do
    covered_by="$(files_that_a_script_test_covers "$script_test" "$1")"
    if [ -n "$covered_by" ]; then
      covered+="$covered_by"$'\n'
      selected+=("$script_test")
      echo "land: script test $script_test, for ${covered_by//$'\n'/ }" >&2
    fi
  done
  while IFS= read -r file; do
    case "$file" in scripts/*) ;; *) continue ;; esac
    case "$covered" in *$'\n'"$file"$'\n'*) ;; *) uncovered+=" $file" ;; esac
  done <<<"$1"
  if [ -n "$uncovered" ]; then
    echo "land: no script test names$uncovered; main runs every script test after the landing" >&2
  fi
  if [ "${#selected[@]}" -gt 0 ]; then echo "${selected[*]}"; fi
}

touches() { grep -qE "$1" <<<"$changed"; }

choose_landing_groups() {
  local group pattern
  landing_groups=()
  while read -r _ group pattern; do
    if touches "$pattern"; then landing_groups+=("$group"); fi
  done < <(awk '$1 == "group"' scripts/landing-tests)
}

locked_packages() {
  git show "$1:$2/Cargo.lock" 2>/dev/null | awk 'BEGIN { RS = ""; FS = "\n" } /\nsource = / { print $2, $3, $4 }' | sort
}

dependency_replaced() {
  [ -n "$(comm -23 <(locked_packages "$(git merge-base "$base" HEAD)" "$1") <(locked_packages HEAD "$1"))" ]
}

crates_naming() {
  local crates_dir="$1" tops
  tops="$(sed -E 's#/.*#/#; s#\.#\\.#g' <<<"$2" | sort -u | paste -sd'|' -)"
  { git grep -oE "($tops)[A-Za-z0-9_./-]*" -- "$crates_dir/*.rs" ':!rust/attnd-linked' || true; } | crates_dir="$crates_dir/" files="$2" awk '
    BEGIN {
      count = split(ENVIRON["files"], list, "\n")
      for (i = 1; i <= count; i++) {
        path = list[i]
        do named[path] = 1; while (sub(/\/[^\/]*$/, "", path) && path ~ /\//)
      }
    }
    {
      crate = substr($0, length(ENVIRON["crates_dir"]) + 1); sub(/\/.*/, "", crate)
      path = $0; sub(/^[^:]*:/, "", path); sub(/[.\/]+$/, "", path)
      if (path in named) print crate
    }
  '
}

builds_the_pty_host=scripts/lib/rust-build-store.sh

crates_to_test() {
  local crates_dir="$1" files="$2" crate
  { cut -d/ -f1 <<<"$files"; crates_naming "$crates_dir" "$files"; } | LC_ALL=C sort -u | while IFS= read -r crate; do
    if [ "$crate" != attnd-linked ] && [ ! -L "$crates_dir/$crate" ] && [ -f "$crates_dir/$crate/Cargo.toml" ]; then echo "$crate"; fi
  done | paste -sd' ' -
}

rust_crates_to_test() {
  crates_to_test rust "$(grep -E "$rust_paths" <<<"$changed" | sed -E "s#^rust/##; s#^(pty-host/.*|ghostty-vt\\.pin)\$#$builds_the_pty_host#" | sort -u)"
}

app_crates_to_test() {
  crates_to_test native/crates "$(grep -E "$app_paths" <<<"$changed" | sed -E 's#^native/crates/##' | sort -u)"
}

landing_test_packages() {
  local package
  awk -v wanted=" ${landing_groups[*]-} " '
    $1 == "group" { selected = index(wanted, " " $2 " ") > 0; next }
    selected && $1 == "go" && !seen[$2]++ { print $2 }
  ' scripts/landing-tests | while IFS= read -r package; do
    if [ -d "$package" ]; then printf '%s ' "$package"; fi
  done
}

choose_landing_tests() {
  local group group_options=()
  [ "$landing_tests" = selected ] && [ "${#landing_groups[@]}" -gt 0 ] || return 0
  for group in "${landing_groups[@]}"; do group_options+=(--group "$group"); done
  go tool test-history land --units-out "$1" --main "$base" "${group_options[@]}" || : >"$1"
}

landing_tests_beside_the_checks() {
  local options=()
  if [ "${#go_checks[@]}" -gt 0 ]; then options+=(--no-go-vet --go-after "$compile_go_lock"); fi
  if touches "$rust_paths" && ! dependency_replaced rust; then options+=(--rust-crates "$(rust_crates_to_test)"); fi
  if touches "$app_paths" && ! dependency_replaced native; then options+=(--app-crates "$(app_crates_to_test)"); fi
  if touches '^native/crates/attn-app/tests/wire/'; then options+=(--wire-as-linux-since "$(git merge-base "$base" HEAD)"); fi
  scripts/landing-tests.sh ${options[@]+"${options[@]}"} "$@"
}

run_landing_tests() {
  local units_file="$1" unit units=()
  shift
  if [ "$landing_tests" = baseline ]; then
    echo "land: running the baseline landing tests (ATTN_LAND_BASELINE=1)"
    landing_tests_beside_the_checks "$@"
    return
  fi
  while IFS= read -r unit || [ -n "$unit" ]; do
    case "$unit" in
      "") ;;
      *) units+=(--unit "$unit") ;;
    esac
  done <"$units_file"
  if [ "${#units[@]}" -eq 0 ]; then
    echo "land: choosing landing tests failed; running the baseline groups $*" >&2
    landing_tests_beside_the_checks "$@"
    return
  fi
  landing_tests_beside_the_checks "${units[@]}"
}

# A stop that came between the start of a job and the line that notes its id would leave the job running.
starts_a_job=""
stop_asked=""
stop_the_gate() {
  stop_asked=1
  [ -n "$starts_a_job" ] || exit 130
}
noted_the_job() {
  starts_a_job=""
  [ -z "$stop_asked" ] || exit 130
}

jobs_beside=()
beside_the_landing_tests() {
  starts_a_job=1
  set -m
  timed_step "$@" </dev/null >"$logs_beside/${#jobs_beside[@]}" 2>&1 &
  set +m
  jobs_beside+=("$!")
  noted_the_job
}
stop_the_jobs_beside() {
  local job
  for ((job = 0; job < ${#jobs_beside[@]}; job++)); do
    [ -n "${jobs_beside[job]}" ] || continue
    kill -TERM -- "-${jobs_beside[job]}" 2>/dev/null || true
    wait "${jobs_beside[job]}" 2>/dev/null || true
  done
}

# Go shares no compile that still runs, so the Go tests wait until this gate closes file descriptor 6, which holds the lock of
# compile-go. The landing tests build attnd meanwhile. 2026-12-28, ai-sandbox: compile-go took 16 s of a gate of 293.
landing_tests_job=""
start_the_landing_tests() {
  starts_a_job=1
  set -m
  timed_step landing-tests run_landing_tests "$units_file" "${landing_groups[@]}" </dev/null 6>&- &
  set +m
  landing_tests_job="$!"
  noted_the_job
}
stop_the_landing_tests() {
  [ -n "$landing_tests_job" ] || return 0
  kill -TERM -- "-$landing_tests_job" 2>/dev/null || true
  wait "$landing_tests_job" 2>/dev/null || true
  landing_tests_job=""
}

# In 41 gates of 24 to 27 December neither check of Rust failed, so the landing tests need not wait for them. In 107
# gates to 27 December the script tests failed in 1 of 82 runs and the phone checks in 0 of 13.
run_landing_tests_beside_the_long_checks() {
  local job status=0
  if touches "$native_paths"; then beside_the_landing_tests check-native scripts/in-gate-clone app-clippy make check-native; fi
  if check_rust_reads_one <<<"$changed"; then beside_the_landing_tests check-rust scripts/in-gate-clone clippy make check-rust; fi
  if [ "${#go_checks[@]}" -gt 0 ]; then exec 6>"$compile_go_lock" && lock_fd 6; fi
  if [ "${#landing_groups[@]}" -gt 0 ]; then start_the_landing_tests; fi
  if [ "${#go_checks[@]}" -gt 0 ]; then
    timed_step compile-go make -s compile-go "GO_PACKAGES=$packages $(landing_test_packages)" 6>&- || status=$?
    [ "$status" -eq 0 ] || stop_the_landing_tests
    exec 6>&-
    [ "$status" -ne 0 ] || beside_the_landing_tests "${go_checks[0]}" make "${go_checks[@]}"
  fi
  if [ -n "$landing_tests_job" ]; then
    wait "$landing_tests_job" || status=$?
    landing_tests_job=""
  fi
  for ((job = 0; job < ${#jobs_beside[@]}; job++)); do
    wait "${jobs_beside[job]}" || status=$?
    jobs_beside[job]=""
    cat "$logs_beside/$job"
  done
  return "$status"
}

timed_make() { timed_step "$1" make "$@"; }

run_checks() {
  local file dir script_tests packages="" go_checks=()
  touches '(^|/)(AGENTS|CLAUDE)\.md$|^\.(agents|claude)/|^docs/internal/|^scripts/(.*/)?README\.md$' && scripts/check-agent-docs
  touches '_test\.go$|^scripts/(check-)?rust-target-tests$' && scripts/check-rust-target-tests
  if touches '\.go$|^go\.(mod|sum)$'; then
    packages='./...'
    if ! touches '^go\.(mod|sum)$'; then
      packages="$(while IFS= read -r file; do
        case "$file" in
          (*.go)
            dir="$(dirname "$file")"
            if compgen -G "$dir/*.go" >/dev/null; then
              printf './%s\n' "$dir"
            fi
            ;;
        esac
      done < <(grep -v '/testdata/' <<<"$changed") | sort -u | paste -sd ' ' -)"
      packages="${packages:-./...}"
    fi
    go_checks=(check-go "GO_PACKAGES=$packages")
  fi
  touches '^internal/protocol/(schema/|constants\.go|binaryframe\.go)|^internal/(setting|garden|prompts|ask|automation|config|crew|inbox|harness|livedoc|sessioncost|statemarker)/|^cmd/cligen/|^blood/surfacegen/|^(workspace\.blood|package\.lock|scripts/blood)$|^internal/catalog/|^internal/surface/|^cli/|^scripts/generate-rust-protocol\.mjs|^mobile/core/src/goValues\.generated\.ts$|^app/scripts/real-app-harness/goValues\.generated\.mjs$|^go\.mod$' && timed_make check-types
  touches '^blood/|^(workspace\.blood|package\.lock|scripts/blood)$' && beside_the_landing_tests check-blood make check-blood
  touches '^internal/protocol/(schema/home_gateway\.tsp|homegateway/)' && timed_make check-home-gateway-compat "HOME_GATEWAY_COMPAT_BASE=$base"
  touches '^internal/store/|^cmd/db-migrations/' && { timed_make check-migrations "MIGRATION_BASE=$base"; timed_make check-schema; }
  touches '^internal/prompts/|^cmd/promptgen/|^internal/catalog/content/|^internal/modules/(guide|luau|programs)\.md$|^internal/modules/attn\.d\.luau$|^internal/surface/guide\.md$|^blood/(surfacegen|promptreaders)/' && timed_make check-prompts "PROMPT_READERS_BASE=$base"
  touches '^(pty-host|native|cli|mobile|rust|scripts/harnesslint)/' && timed_make lint-harness
  touches '^cli/' && timed_make check-cli
  touches '^app/' && timed_make check-harness
  touches '^app/|^sdk/|^cmd/prompt-editor/(web|test)/|^lint/|^\.oxlintrc\.json$' && timed_make lint-js
  touches '^native/browser-runtime/|^native/crates/attn-app/src/browser/runtime\.js$' && timed_make check-browser-runtime
  touches '^mobile/|^lint/|^internal/cloudlink/testdata/|^native/crates/attn-(app/src/desktop/role_icon|ui/src/icon)\.rs$' && beside_the_landing_tests check-mobile make check-mobile
  script_tests="$(timed_step choose-script-tests script_tests_for "$changed")"
  if [ -n "$script_tests" ]; then
    beside_the_landing_tests test-scripts make test-scripts "SCRIPT_TESTS=$script_tests"
  fi
  run_landing_tests_beside_the_long_checks
}

sync_history() {
  [ "$landing_tests" = selected ] || return 0
  go tool test-history sync || echo "land: $1" >&2
}

forget_old_records() {
  local records
  records="$(git rev-parse --git-common-dir)"
  [ ! -d "$records/attn-land-scenarios" ] || find "$records/attn-land-scenarios" -type f -mtime +7 -delete 2>/dev/null || true
  # 473 landings in 4 days over all machines at about 1 KB each is 4 MB in 30 days (2026-12-26).
  [ ! -d "$records/attn-land-steps" ] || find "$records/attn-land-steps" -type f -mtime +30 -delete 2>/dev/null || true
}

write_steps() {
  local status="$1" records verdict
  case "$status" in 0) verdict=passed ;; 130) verdict=stopped ;; *) verdict=failed ;; esac
  records="$(git rev-parse --git-common-dir)/attn-land-steps"
  mkdir -p "$records"
  awk -v commit="$(git rev-parse HEAD)" -v machine="$(hostname)" -v started="$gate_started_at" -v verdict="$verdict" -v seconds="$SECONDS" -v gate_start=$(($(date +%s) - SECONDS)) '
    { name = $0; sub(/^[0-9]+ [0-9]+ /, "", name); failed = sub(/ \(failed\)$/, "", name) ? ", \"failed\": true" : ""
      steps = steps (NR > 1 ? ", " : "") "{\"name\": \"" name "\", \"start\": " $2 - gate_start ", \"seconds\": " $1 failed "}" }
    END { printf "{\"commit\": \"%s\", \"machine\": \"%s\", \"startedAt\": \"%s\", \"verdict\": \"%s\", \"gate\": {\"seconds\": %d, \"steps\": [%s]}}\n", commit, machine, started, verdict, seconds, steps }
  ' "$ATTN_LAND_STEPS" >"$records/${gate_started_at//:/}-$$.json"
}

name_steps_of_a_slow_gate() {
  local limit
  limit="$(awk '$1 == "gate" { print $2 }' scripts/check-limits)"
  [ "$SECONDS" -ge $((limit * 60)) ] || return 0
  sort -rn "$ATTN_LAND_STEPS" | awk -v minutes=$(((SECONDS + 59) / 60)) -v limit="$limit" '
    $3 != "landing-tests" && ++count <= 3 { seconds = $1; sub(/^[0-9]+ [0-9]+ /, ""); steps = steps (count > 1 ? ", " : "") $0 " " seconds " s" }
    END { printf "land: the gate took %d min, over its limit of %d min. Longest steps: %s\n", minutes, limit, steps }
  '
}

finish_gate() {
  local status=$?
  stop_scenario_step
  stop_linux_clippy
  stop_the_landing_tests
  stop_the_jobs_beside
  write_steps "$status" || echo "land: the seconds of the gate steps were not written" >&2
  name_steps_of_a_slow_gate || echo "land: could not tell whether the gate went over its limit" >&2
  rm -rf "$units_file" "$compile_go_lock" "$logs_beside" "$linux_clippy_log" "$ATTN_LAND_STEPS"
}

scenario_step=""
stop_scenario_step() {
  [ -n "$scenario_step" ] || return 0
  kill -TERM "$scenario_step" 2>/dev/null || return 0
  wait "$scenario_step" 2>/dev/null || true
  echo "land: stopped the scenario step, because the checks failed or the land was interrupted" >&2
}

linux_clippy=""
stop_linux_clippy() {
  [ -n "$linux_clippy" ] || return 0
  kill -TERM -- "-$linux_clippy" 2>/dev/null || true
  wait "$linux_clippy" 2>/dev/null || true
}

take_linux_clippy_verdict() {
  local finished="$linux_clippy" status=0
  [ -n "$linux_clippy" ] || return 0
  if [ ! -s "$linux_clippy_log" ]; then
    echo "land: Linux clippy was still running when every other check had passed, so CI's Linux Native job checks it instead" >&2
    return
  fi
  linux_clippy=""
  wait "$finished" || status=$?
  cat "$linux_clippy_log"
  return "$status"
}

gate_started_at="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
units_file="$(mktemp "${TMPDIR:-/tmp}/attn-land-units.XXXXXX")"
logs_beside="$(mktemp -d "${TMPDIR:-/tmp}/attn-land-beside.XXXXXX")"
compile_go_lock="$(mktemp "${TMPDIR:-/tmp}/attn-land-compile-go.XXXXXX")"
linux_clippy_log="$(mktemp "${TMPDIR:-/tmp}/attn-land-linux-clippy.XXXXXX")"
ATTN_LAND_STEPS="$(mktemp "${TMPDIR:-/tmp}/attn-land-steps.XXXXXX")"
export ATTN_LAND_STEPS
trap finish_gate EXIT
trap stop_the_gate INT TERM HUP

scripts/check-cloud-relay-privacy
scripts/check-no-new-go "$base"
changed="$(git diff --no-renames --name-only "$base...HEAD")"
choose_landing_groups

timed_step choose-tests choose_landing_tests "$units_file"
scripts/land-linux.sh "$base" &
scenario_step=$!
if touches "$native_paths" && [ "$(uname -s)" != Linux ]; then
  perl -e 'setpgrp; exec @ARGV' scripts/native-clippy-on-linux >"$linux_clippy_log" 2>&1 &
  linux_clippy=$!
fi
run_checks
step="$scenario_step"
scenario_step=""
wait "$step"
take_linux_clippy_verdict

timed_step sync-history sync_history "this landing's test receipts upload at the next sync"
forget_old_records
if [ "$(uname -s)" = Linux ]; then setsid scripts/build-main-attnd "$PPID" & fi
