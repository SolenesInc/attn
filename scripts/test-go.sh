#!/usr/bin/env bash

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$root/scripts/lib/test-git.sh"

starts_a_full_list() {
  local arg
  case "${1:-}" in --provide-test-binaries) return 1 ;; --packages) ;; *) return 0 ;; esac
  for arg in "$@"; do
    case "$arg" in -run | -run=*) return 1 ;; esac
  done
  for arg in "$@"; do
    case "$arg" in ./... | ./internal/... | ./internal/daemon | ./cmd/attnd) return 0 ;; esac
  done
  return 1
}
if starts_a_full_list "$@"; then
  "$root/scripts/refuse-full-list" "scripts/test-go.sh $*" "./scripts/test-go.sh --packages -run '^TestName$' ./internal/daemon"
fi

daemon_package="github.com/victorarias/attn/internal/daemon"
cli_package="github.com/victorarias/attn/cmd/attnd"
bridge_package="github.com/victorarias/attn/internal/bridge"
ptybackend_package="github.com/victorarias/attn/internal/ptybackend"
shard_count="${ATTN_GO_TEST_SHARDS:-4}"
cli_shard_count=6
max_jobs="${ATTN_GO_TEST_MAX_JOBS:-4}"
serial_attn="${ATTN_GO_TEST_SERIAL_ATTN:-}"
package_parallelism="${ATTN_GO_TEST_PACKAGE_PARALLELISM:-4}"
test_gomaxprocs="${ATTN_GO_TEST_GOMAXPROCS:-${GOMAXPROCS:-3}}"
# -p 4 packages at GOMAXPROCS=3 on a 4-vCPU runner, and Go's -timeout counts
# the starvation. 1200s is a tripwire, also for --packages runs, past a 143.3s healthy pass (2026-09-01).
test_timeout="${ATTN_GO_TEST_TIMEOUT:-1200s}"

if ! [[ "$shard_count" =~ ^[1-9][0-9]*$ ]]; then
  echo "ATTN_GO_TEST_SHARDS must be a positive integer, got: $shard_count" >&2
  exit 2
fi
if ! [[ "$max_jobs" =~ ^[1-9][0-9]*$ ]]; then
  echo "ATTN_GO_TEST_MAX_JOBS must be a positive integer, got: $max_jobs" >&2
  exit 2
fi
if ! [[ "$package_parallelism" =~ ^[1-9][0-9]*$ ]]; then
  echo "ATTN_GO_TEST_PACKAGE_PARALLELISM must be a positive integer, got: $package_parallelism" >&2
  exit 2
fi
if ! [[ "$test_gomaxprocs" =~ ^[1-9][0-9]*$ ]]; then
  echo "ATTN_GO_TEST_GOMAXPROCS must be a positive integer, got: $test_gomaxprocs" >&2
  exit 2
fi
export GOMAXPROCS="$test_gomaxprocs"
# GOGC=400 cut the Go suite from 756 to 716 CPU-s. The worst CI job group from a
# cold build cache peaks at 3.03 GiB of its 16 GB runner, up from 2.55 (2026-11-04).
export GOGC="${GOGC:-400}"

go_bin="$(command -v go)"
GOFLAGS="$("$go_bin" env GOFLAGS) -trimpath -ldflags=-w"
export GOFLAGS
CGO_CFLAGS="$(cat "$root/go-cgo-cflags")"
export CGO_CFLAGS
test_root="$(mktemp -d "${TMPDIR:-/tmp}/attn-go-test.XXXXXX")"
# shellcheck disable=SC2329 # invoked indirectly by trap
cleanup() {
  rm -rf "$test_root"
}
trap cleanup EXIT

# Scope the entire test process tree away from production ~/.attn. Package
# TestMain functions add their own isolation, but the runner must also protect
# packages and subprocesses before any package-level setup executes. Keep the
# outer path stable so Go can reuse successful test results; TestMain still
# replaces it with a fresh per-process directory whenever tests actually run.
runner_hash="$(cd "$root" && shasum -a 256 scripts/test-go.sh scripts/lib/test-git.sh | shasum -a 256 | awk '{ print $1 }')"
cache_namespace="$(printf '%s\n%s\n' "$($go_bin env GOVERSION)" "$runner_hash" | shasum -a 256 | awk '{ print $1 }')"
test_cache_root="${TMPDIR:-/tmp}/attn-go-test-cache/$cache_namespace"
# Each kept attn binary is 57 MB, and each fake agent less, one per build a run tested: 48 of them filled
# 2.7 GB of a 16 GB tmpfs /tmp in a morning (2026-11-03), so they live beside
# Go's build cache on disk. A binary no run touched for 60 minutes is removed:
# 3x the 1200s test timeout, so no healthy run loses its own.
e2e_store="$(dirname "$("$go_bin" env GOCACHE)")/attn/go-test-e2e"
e2e_binary_idle_minutes=60
pty_host_variants_wanted=""
rust_drivers_wanted=""
mkdir -p "$test_cache_root/data"
export ATTN_DATA_DIR="$test_cache_root/data"
# ATTN_INSTANCE goes too: an explicit data dir with an instance name that resolves
# elsewhere is the contradiction config.ValidateInstanceRouting refuses, and a
# test run must not inherit which instance the developer's shell happens to hold.
unset ATTN_DB_PATH ATTN_SOCKET_PATH ATTN_CONFIG_PATH ATTN_PLUGIN_DIR ATTN_INSTANCE

# Tests should exercise Git itself, not an environment-specific command wrapper.
test_git="$(resolve_test_git)"
test_git_hash="$(shasum -a 256 "$test_git" | awk '{ print $1 }')"
test_git_key="$(printf '%s\n%s\n' "$test_git" "$test_git_hash" | shasum -a 256 | awk '{ print $1 }')"
test_bin_dir="$test_cache_root/git/$test_git_key"
mkdir -p "$test_bin_dir"
if [ ! -e "$test_bin_dir/git" ]; then
  ln -s "$test_git" "$test_bin_dir/git" 2>/dev/null || true
fi
if [ ! -L "$test_bin_dir/git" ] || [ "$(readlink "$test_bin_dir/git")" != "$test_git" ]; then
  echo "cached test Git does not point to $test_git: $test_bin_dir/git" >&2
  exit 2
fi
export PATH="$test_bin_dir:$PATH"

if [ "$("$go_bin" env CGO_ENABLED)" = 1 ]; then
  case "$("$go_bin" env GOOS)_$("$go_bin" env GOARCH)" in
    darwin_arm64|linux_amd64|linux_arm64)
      "$root/scripts/build-libghostty-vt.sh"
      "$root/scripts/build-attnd-linked.sh"
      ;;
  esac
fi

# Process-level tests need the real attn executable, and test worlds install the
# small fake agent as every fake harness. Build each once for the whole run
# instead of independently inside each test process, and normalize an explicitly
# supplied binary the same way. Tests read the paths from ATTN_E2E_BIN and
# ATTN_FAKEAGENT_BIN, so Go's test cache keys on them: a content-addressed path
# changes whenever the executable changes, and a cached result never hides a new
# binary built from source outside the test's own package. Without a VCS stamp
# the executable, and so the path, stays the same across commits that leave its
# source unchanged.
snapshot_format="$(bash "$root/scripts/snapshot-format.sh")"

start_test_binary_build() {
  local env_var="$1" name="$2" package="$3" source_bin="${!1:-}"
  case "$source_bin" in "$e2e_store"/*) return 0 ;; esac
  if [ -z "$source_bin" ]; then
    "$go_bin" -C "$root" build -buildvcs=false -ldflags "-w -X github.com/victorarias/attn/internal/buildinfo.SnapshotFormat=$snapshot_format" -o "$test_root/$name" "$package" &
    test_binary_builds+=("$!")
  elif [ ! -x "$source_bin" ]; then
    echo "$env_var is not executable: $source_bin" >&2
    exit 2
  fi
}

# With its debug info attnd is 645 MB, 566 on a Mac, and the update tests held 7.1 GB of its copies in memory (2026-12-25).
provide_attnd() {
  local built
  built="$(ATTN_RUST_ATTND_PROFILE="${ATTN_RUST_ATTND_PROFILE:-debug}" bash "$root/scripts/lib/rust-build-store.sh" provide rust-attnd)" || return 1
  cp "$built" "$test_root/attnd"
  strip "$test_root/attnd"
}

# After a change in cli/ the release form took 80 to 101 s; the debug one takes 21 s from nothing (2026-12-27).
provide_attn() {
  ATTN_RUST_CLI_PROFILE="${ATTN_RUST_CLI_PROFILE:-debug}" bash "$root/scripts/rust-cli.sh" build --out "$test_root/attn" || return 1
  strip "$test_root/attn"
}

start_attn_binaries_build() {
  case "${ATTN_E2E_BIN:-}" in "$e2e_store"/*) return 0 ;; esac
  if [ -n "${ATTN_E2E_BIN:-}" ]; then
    if [ ! -x "$ATTN_E2E_BIN" ]; then
      echo "ATTN_E2E_BIN is not executable: $ATTN_E2E_BIN" >&2
      exit 2
    fi
    return 0
  fi
  provide_attnd &
  test_binary_builds+=("$!")
  provide_attn &
  test_binary_builds+=("$!")
}

start_pty_host_build() {
  case "${ATTN_TEST_PTY_HOST:-}" in "$e2e_store"/*) return 0 ;; esac
  if [ -n "${ATTN_TEST_PTY_HOST:-}" ]; then
    if [ ! -x "$ATTN_TEST_PTY_HOST" ]; then
      echo "ATTN_TEST_PTY_HOST is not executable: $ATTN_TEST_PTY_HOST" >&2
      exit 2
    fi
    return 0
  fi
  bash "$root/scripts/lib/rust-build-store.sh" provide attn-pty-host >"$test_root/pty-host-path" 2>"$test_root/pty-host-build.log" &
  test_binary_builds+=("$!")
}

start_pty_host_variants_build() {
  if [ -n "${ATTN_TEST_PTY_HOST_VARIANTS:-}" ]; then
    if [ ! -d "$ATTN_TEST_PTY_HOST_VARIANTS" ]; then
      echo "ATTN_TEST_PTY_HOST_VARIANTS is not a directory: $ATTN_TEST_PTY_HOST_VARIANTS" >&2
      exit 2
    fi
    return 0
  fi
  bash "$root/scripts/lib/rust-build-store.sh" provide-variants "$root/pty-host/test-variants" >"$test_root/pty-host-variants-path" 2>"$test_root/pty-host-variants-build.log" &
  test_binary_builds+=("$!")
}

start_rust_drivers_build() {
  [ -z "${ATTN_TERMINALS_DRIVER:-}" ] || [ -z "${ATTN_LINKS_DRIVER:-}" ] || return 0
  (cd "$root/rust" && cargo build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver) &
  test_binary_builds+=("$!")
  ATTN_TERMINALS_DRIVER="$root/rust/target/debug/examples/backend_driver"
  ATTN_LINKS_DRIVER="$root/rust/target/debug/examples/bridge_driver"
}

want_binaries_of_packages() {
  local arg patterns=() selected
  for arg in "$@"; do
    case "$arg" in . | ./* | github.com/victorarias/attn | github.com/victorarias/attn/*) patterns+=("$arg") ;; esac
  done
  [ "${#patterns[@]}" -gt 0 ] || return 0
  selected="$("$go_bin" list -e "${patterns[@]}" 2>/dev/null)" || true
  ! grep -qxF -e "$cli_package" -e "$ptybackend_package" <<<"$selected" || pty_host_variants_wanted=1
  ! grep -qxF -e "$bridge_package" -e "$ptybackend_package" <<<"$selected" || rust_drivers_wanted=1
}

place_in_store() {
  local source_bin="$1" cache_dir="$2" name="$3" hash cached_hash
  hash="$(shasum -a 256 "$source_bin" | awk '{ print $1 }')"
  cached_hash=""
  if [ -f "$cache_dir/$name" ]; then
    cached_hash="$(shasum -a 256 "$cache_dir/$name" | awk '{ print $1 }')"
  fi
  if [ "$cached_hash" != "$hash" ]; then
    cp "$source_bin" "$cache_dir/$name.$$.tmp"
    chmod +x "$cache_dir/$name.$$.tmp"
    mv -f "$cache_dir/$name.$$.tmp" "$cache_dir/$name"
  fi
}

store_test_binary() {
  local env_var="$1" name="$2" source_bin="${!1:-$test_root/$2}" sibling="" hash cache_dir
  case "$source_bin" in "$e2e_store"/*) return 0 ;; esac
  if [ "$name" = attn ] && [ -x "$(dirname "$source_bin")/attnd" ]; then
    sibling="$(dirname "$source_bin")/attnd"
  fi
  hash="$(cat "$source_bin" ${sibling:+"$sibling"} | shasum -a 256 | awk '{ print $1 }')"
  cache_dir="$e2e_store/$hash"
  mkdir -p "$cache_dir"
  touch "$cache_dir"
  find "$e2e_store" -mindepth 1 -maxdepth 1 -type d -mmin "+$e2e_binary_idle_minutes" -exec rm -rf {} +
  [ -z "$sibling" ] || place_in_store "$sibling" "$cache_dir" attnd
  place_in_store "$source_bin" "$cache_dir" "$name"
  printf -v "$env_var" '%s' "$cache_dir/$name"
  export "${env_var?}"
}

tests_selected() {
  local prefix="$1" arg list_args=() run=. run_value_next="" listed
  shift
  for arg in "$@"; do
    if [ -n "$run_value_next" ]; then
      run="$arg" run_value_next=""
      continue
    fi
    case "$arg" in
      -run) run_value_next=1 ;;
      -run=*) run="${arg#*=}" ;;
      -json | -v) ;;
      *) list_args+=("$arg") ;;
    esac
  done
  listed="$("$go_bin" test -vet=off -list "${run%%/*}" ${list_args[@]+"${list_args[@]}"} 2>/dev/null)" || {
    echo "test-go: could not list the run's tests, so $prefix tests get no Rust binary" >&2
    return 1
  }
  grep -q "^$prefix" <<<"$listed"
}

start_native_app_provide() {
  case "${ATTN_E2E_BIN:-}" in "$e2e_store"/*) return 0 ;; esac
  [ -z "${ATTN_NATIVE_APP_BIN:-}" ] && [ -z "${CI:-}" ] || return 0
  tests_selected TestTheNativeApp "$@" || return 0
  ATTN_RUST_APP_PROFILE="${ATTN_RUST_APP_PROFILE:-debug}" bash "$root/scripts/lib/rust-build-store.sh" provide attn-app >"$test_root/attn-app-path" &
  test_binary_builds+=("$!")
}

start_module_checker_provide() {
  [ -z "${ATTN_MODULE_CHECK_BIN:-}" ] && [ -z "${CI:-}" ] || return 0
  tests_selected TestModules "$@" || return 0
  ATTN_RUST_APP_PROFILE="${ATTN_RUST_APP_PROFILE:-debug}" bash "$root/scripts/lib/rust-build-store.sh" provide attn-module-check >"$test_root/module-check-path" &
  test_binary_builds+=("$!")
}

provide_test_binaries() {
  local arg build_pid compile_ahead=() test_binary_builds=() build_log
  while [ "$1" != -- ]; do
    compile_ahead+=("$1")
    shift
  done
  shift
  for arg in "$@"; do
    case "$arg" in
      -short | -short=true) return 0 ;;
    esac
  done
  bash "$root/scripts/lib/rust-build-store.sh" ensure-toolchain attn
  start_attn_binaries_build
  start_test_binary_build ATTN_FAKEAGENT_BIN fakeagent ./scripts/fakeagent
  start_test_binary_build ATTN_FAKE_PTY_HOST_BIN fakeptyhost ./scripts/fakeptyhost
  start_pty_host_build
  [ -z "$pty_host_variants_wanted" ] || start_pty_host_variants_build
  [ -z "$rust_drivers_wanted" ] || start_rust_drivers_build
  if [ "${#test_binary_builds[@]}" -gt 0 ] && [ "${#compile_ahead[@]}" -gt 0 ]; then
    "$go_bin" list -test -deps -export "${compile_ahead[@]}" >/dev/null 2>&1 || true
  fi
  start_native_app_provide "$@"
  start_module_checker_provide "$@"
  for build_pid in ${test_binary_builds[@]+"${test_binary_builds[@]}"}; do
    wait "$build_pid" || {
      for build_log in "$test_root/pty-host-build.log" "$test_root/pty-host-variants-build.log"; do
        [ ! -f "$build_log" ] || cat "$build_log" >&2
      done
      exit 1
    }
  done
  [ ! -f "$test_root/pty-host-path" ] || ATTN_TEST_PTY_HOST="$(cat "$test_root/pty-host-path")"
  if [ -f "$test_root/pty-host-variants-path" ]; then
    ATTN_TEST_PTY_HOST_VARIANTS="$(cat "$test_root/pty-host-variants-path")"
    export ATTN_TEST_PTY_HOST_VARIANTS
  fi
  store_test_binary ATTN_E2E_BIN attn
  store_test_binary ATTN_FAKEAGENT_BIN fakeagent
  store_test_binary ATTN_FAKE_PTY_HOST_BIN fakeptyhost
  store_test_binary ATTN_TEST_PTY_HOST attn-pty-host
  if [ -n "$rust_drivers_wanted" ]; then
    store_test_binary ATTN_TERMINALS_DRIVER backend_driver
    store_test_binary ATTN_LINKS_DRIVER bridge_driver
  fi
  if [ -f "$test_root/attn-app-path" ]; then
    ATTN_NATIVE_APP_BIN="$(cat "$test_root/attn-app-path")"
    export ATTN_NATIVE_APP_BIN
    echo "test-go: attn-app $ATTN_NATIVE_APP_BIN" >&2
  fi
  if [ -f "$test_root/module-check-path" ]; then
    ATTN_MODULE_CHECK_BIN="$(cat "$test_root/module-check-path")"
    export ATTN_MODULE_CHECK_BIN
    echo "test-go: attn-module-check $ATTN_MODULE_CHECK_BIN" >&2
  fi
}

if [ "${1:-}" = "--provide-test-binaries" ]; then
  test_binaries_out="$2"
  shift 2
  unset GOMAXPROCS
  want_binaries_of_packages "$@"
  provide_test_binaries "$@"
  printf '%s\n%s\n%s\n%s\n%s\n%s\n%s\n%s\n%s\n' "$ATTN_E2E_BIN" "$ATTN_FAKEAGENT_BIN" "$ATTN_TEST_PTY_HOST" "${ATTN_NATIVE_APP_BIN:-}" "${ATTN_TEST_PTY_HOST_VARIANTS:-}" "${ATTN_MODULE_CHECK_BIN:-}" "${ATTN_TERMINALS_DRIVER:-}" "${ATTN_LINKS_DRIVER:-}" "$ATTN_FAKE_PTY_HOST_BIN" >"$test_binaries_out"
  exit 0
fi

if [ "${1:-}" = "--packages" ]; then
  shift
  capture_options=()
  while [ "$#" -gt 1 ] && { [ "$1" = --unit ] || [ "$1" = --receipt-out ]; }; do
    capture_options+=("$1" "$2")
    shift 2
  done
  unit_packages=()
  for ((i = 0; i < ${#capture_options[@]}; i += 2)); do
    if [ "${capture_options[$i]}" = --unit ]; then
      read -r _ package _ <<<"${capture_options[$((i + 1))]}"
      unit_packages+=("$package")
    fi
  done
  want_binaries_of_packages ${unit_packages[@]+"${unit_packages[@]}"} "$@"
  provide_test_binaries ${unit_packages[@]+"${unit_packages[@]}"} -- "$@"
  status=0
  "$go_bin" tool test-history capture go ${capture_options[@]+"${capture_options[@]}"} -- -timeout "$test_timeout" "$@" || status=$?
  exit "$status"
fi

selected_jobs=()
while [ "${1:-}" = "--job" ]; do
  if [ "$#" -lt 2 ]; then
    echo "--job needs a job name" >&2
    exit 2
  fi
  selected_jobs+=("$2")
  shift 2
done

job_names=(packages)
for ((shard = 1; shard <= shard_count; shard++)); do job_names+=("daemon-$shard"); done
for ((shard = 1; shard <= cli_shard_count; shard++)); do job_names+=("attn-$shard"); done
for job in ${selected_jobs[@]+"${selected_jobs[@]}"}; do
  if ! printf '%s\n' "${job_names[@]}" | grep -qxF -- "$job"; then
    echo "unknown --job $job; the jobs are: ${job_names[*]}" >&2
    exit 2
  fi
done

job_selected() {
  local job
  [ "${#selected_jobs[@]}" -eq 0 ] && return 0
  for job in "${selected_jobs[@]}"; do
    [ "$job" = "$1" ] && return 0
  done
  return 1
}

any_job_selected() {
  local prefix="$1" count="$2" shard
  for ((shard = 1; shard <= count; shard++)); do
    job_selected "$prefix-$shard" && return 0
  done
  return 1
}

shard_packages=()
! any_job_selected daemon "$shard_count" || shard_packages+=(./internal/daemon)
if any_job_selected attn "$cli_shard_count"; then
  shard_packages+=(./cmd/attnd)
  pty_host_variants_wanted=1
fi
"$go_bin" -C "$root" build -o "$test_root/test-history" ./scripts/test-history &
test_history_build="$!"
provide_test_binaries ${shard_packages[@]+"${shard_packages[@]}"} -- "$@" ./...
wait "$test_history_build"

# The go vet of go test runs here, once for all the shards of a package.
list_tests() {
  local package_dir="$1" tests_file="$2"
  "$go_bin" test -list '^Test' "$package_dir" | awk '/^Test/ { print }' >"$tests_file"
  if [ ! -s "$tests_file" ]; then
    echo "no tests discovered in $package_dir" >&2
    exit 1
  fi
}

names=()
logs=()

queue_job() {
  local name="$1"
  shift
  job_selected "$name" || return 0
  local index="${#names[@]}"
  local log="$test_root/$name.log"
  local job_script="$test_root/job-$index.sh"
  {
    printf 'cd %q && exec %q capture go --shard %q --' "$root" "$test_root/test-history" "$name"
    if [ "$#" -gt 0 ]; then
      printf ' %q' "$@"
    fi
    printf '\n'
  } >"$job_script"
  names+=("$name")
  logs+=("$log")
}

# Daemon (4) on Linux and Daemon (3) on macOS run these two packages with --packages, which builds the Rust drivers.
if job_selected packages; then
  packages_file="$test_root/packages"
  "$go_bin" list ./... | grep -vxF -e "$daemon_package" -e "$cli_package" -e "$bridge_package" -e "$ptybackend_package" >"$packages_file"
  packages=()
  while IFS= read -r package; do
    packages+=("$package")
  done <"$packages_file"
  queue_job packages -timeout "$test_timeout" -p "$package_parallelism" "$@" "${packages[@]}"
fi

queue_shards() {
  local name_prefix="$1" count="$2" package_dir="$3"
  shift 3
  any_job_selected "$name_prefix" "$count" || return 0
  local tests_file="$test_root/$name_prefix-tests" shard=0 regex
  list_tests "$package_dir" "$tests_file"
  while [ "$shard" -lt "$count" ]; do
    regex="$(awk -v count="$count" -v target="$shard" '
      (NR - 1) % count == target {
        if (tests != "") tests = tests "|"
        tests = tests $0
      }
      END { print "^(" tests ")$" }
    ' "$tests_file")"
    queue_job "$name_prefix-$((shard + 1))" -vet=off -timeout "$test_timeout" "$@" -run "$regex" "$package_dir"
    shard=$((shard + 1))
  done
}

queue_shards attn "$cli_shard_count" ./cmd/attnd "$@"
queue_shards daemon "$shard_count" ./internal/daemon "$@"

run_worker() {
  local worker_id="$1" index=0 status
  while [ "$index" -lt "${#names[@]}" ]; do
    if [ -n "$serial_attn" ] && [ "$worker_id" -gt 0 ] && [[ "${names[$index]}" == attn-* ]]; then
      index=$((index + 1))
      continue
    fi
    if mkdir "$test_root/claim-$index" 2>/dev/null; then
      status=0
      "${BASH:-bash}" "$test_root/job-$index.sh" </dev/null >"${logs[$index]}" 2>&1 || status=$?
      printf '%s\n' "$status" >"$test_root/status-$index"
    fi
    index=$((index + 1))
  done
}

worker_count="$max_jobs"
if [ "${#names[@]}" -lt "$worker_count" ]; then
  worker_count="${#names[@]}"
fi
worker_pids=()
worker=0
while [ "$worker" -lt "$worker_count" ]; do
  run_worker "$worker" &
  worker_pids+=("$!")
  worker=$((worker + 1))
done

failed=0
worker=0
while [ "$worker" -lt "${#worker_pids[@]}" ]; do
  wait "${worker_pids[$worker]}" || failed=1
  worker=$((worker + 1))
done

index=0
while [ "$index" -lt "${#names[@]}" ]; do
  status="$(cat "$test_root/status-$index" 2>/dev/null || echo 1)"
  if [ "$status" = "0" ]; then
    cat "${logs[$index]}"
  else
    [ ! -f "${logs[$index]}" ] || cat "${logs[$index]}" >&2
    echo "Go test job failed: ${names[$index]}" >&2
    failed=1
  fi
  index=$((index + 1))
done

exit "$failed"
