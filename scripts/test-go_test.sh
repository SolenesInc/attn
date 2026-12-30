#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-test-go-queue.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin" "$work/gocache" "$work/active"

cat >"$work/fake-test-history.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
shard=""
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--shard" ]; then
    shard="$2"
    shift 2
    continue
  fi
  shift
done
mkdir -p "$FAKE_WORK/active"
: >"$FAKE_WORK/active/$shard"
active_count="$(find "$FAKE_WORK/active" -mindepth 1 -maxdepth 1 | wc -l | tr -d ' ')"
printf '%s %s\n' "$shard" "$active_count" >>"$FAKE_WORK/observed-active"
printf '%s\n' "$shard" >&3
IFS= read -r -t 10 _ <"$FAKE_WORK/release-$shard.fifo"
rm -f "$FAKE_WORK/active/$shard"
echo "output from $shard"
if [ "$shard" = "${FAKE_FAIL_SHARD:-}" ]; then
  echo "failure detail from $shard" >&2
  exit 1
fi
EOF
chmod +x "$work/fake-test-history.sh"

cat >"$work/bin/go" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" = "-C" ]; then
  shift 2
fi
case "${1:-}" in
  env)
    case "${2:-}" in
      GOFLAGS) echo "" ;;
      GOVERSION) echo "go1.fake" ;;
      GOCACHE) echo "$FAKE_WORK/gocache" ;;
      CGO_ENABLED) echo "0" ;;
      *) echo "" ;;
    esac
    ;;
  build)
    out=""
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "-o" ]; then
        out="$2"
        shift 2
        continue
      fi
      shift
    done
    cp "$FAKE_WORK/fake-test-history.sh" "$out"
    chmod +x "$out"
    ;;
  list)
    echo "github.com/victorarias/attn/internal/fake"
    ;;
  test)
    printf 'TestA\nTestB\nTestC\nTestD\nTestE\nTestF\n'
    ;;
  *)
    echo "unexpected fake go command: $*" >&2
    exit 99
    ;;
esac
EOF
chmod +x "$work/bin/go"

fail() {
  echo "FAIL: $1" >&2
  exit 1
}

run_queue_case() {
  local case_dir="$work/$1" fail_shard="$2" expected_status="$3"
  mkdir -p "$case_dir/gocache" "$case_dir/active"
  cp "$work/fake-test-history.sh" "$case_dir/fake-test-history.sh"
  mkfifo "$case_dir/started.fifo"
  local jobs=(packages attn-1 daemon-1 daemon-2 daemon-3 daemon-4)
  local j
  for j in "${jobs[@]}"; do
    mkfifo "$case_dir/release-$j.fifo"
  done

  (
    exec 3>"$case_dir/started.fifo"
    CI=true \
    FAKE_WORK="$case_dir" \
    FAKE_FAIL_SHARD="$fail_shard" \
    ATTN_GO_TEST_SHARDS=4 \
    ATTN_GO_TEST_MAX_JOBS=2 \
    PATH="$work/bin:$PATH" \
      bash "$root/scripts/test-go.sh" \
        --job packages --job attn-1 \
        --job daemon-1 --job daemon-2 --job daemon-3 --job daemon-4 \
        -short >"$case_dir/stdout" 2>"$case_dir/stderr"
  ) &
  local runner_pid="$!"

  exec 5<"$case_dir/started.fifo"

  local j1="" j2="" j3="" j4="" j5="" j6=""
  IFS= read -r j1 <&5 || fail "$1: missing first started job"
  IFS= read -r j2 <&5 || fail "$1: missing second started job"

  case "$j1:$j2" in
    packages:attn-1 | attn-1:packages) ;;
    *) fail "$1: expected packages and attn-1 to start first, got $j1 and $j2" ;;
  esac

  # Release only j1 while j2 stays blocked; daemon-1 must start immediately without waiting for j2.
  printf 'go\n' >"$case_dir/release-$j1.fifo"
  IFS= read -r j3 <&5 || fail "$1: missing third started job"
  [ "$j3" = "daemon-1" ] || fail "$1: expected daemon-1 third, got $j3"
  [ -f "$case_dir/active/$j2" ] || fail "$1: expected $j2 to still be running while $j3 started"

  # Release daemon-1 -> daemon-2 starts while j2 is still blocked.
  printf 'go\n' >"$case_dir/release-$j3.fifo"
  IFS= read -r j4 <&5 || fail "$1: missing fourth started job"
  [ "$j4" = "daemon-2" ] || fail "$1: expected daemon-2 fourth, got $j4"
  [ -f "$case_dir/active/$j2" ] || fail "$1: expected $j2 to still be running while $j4 started"

  # Release daemon-2 (which fails in the failing case) -> daemon-3 must still start.
  printf 'go\n' >"$case_dir/release-$j4.fifo"
  IFS= read -r j5 <&5 || fail "$1: missing fifth started job"
  [ "$j5" = "daemon-3" ] || fail "$1: expected daemon-3 fifth, got $j5"

  # Now release j2 -> daemon-4 starts.
  printf 'go\n' >"$case_dir/release-$j2.fifo"
  IFS= read -r j6 <&5 || fail "$1: missing sixth started job"
  [ "$j6" = "daemon-4" ] || fail "$1: expected daemon-4 sixth, got $j6"

  # Release the last two running jobs.
  printf 'go\n' >"$case_dir/release-$j5.fifo"
  printf 'go\n' >"$case_dir/release-$j6.fifo"

  exec 5<&-
  local actual_status=0
  wait "$runner_pid" || actual_status=$?
  [ "$actual_status" = "$expected_status" ] || fail "$1: expected exit $expected_status, got $actual_status"

  local max_active
  max_active="$(awk 'max < $2 { max = $2 } END { print max + 0 }' "$case_dir/observed-active")"
  [ "$max_active" -le 2 ] || fail "$1: observed $max_active active jobs, exceeds ATTN_GO_TEST_MAX_JOBS=2"
  [ "$(wc -l <"$case_dir/observed-active" | tr -d ' ')" -eq 6 ] || fail "$1: expected 6 jobs to run"

  for j in "${jobs[@]}"; do
    if [ "$j" = "$fail_shard" ]; then
      grep -qF "output from $j" "$case_dir/stderr" || fail "$1: missing failing job output on stderr for $j"
      grep -qF "failure detail from $j" "$case_dir/stderr" || fail "$1: missing failing job stderr detail for $j"
      grep -qF "Go test job failed: $j" "$case_dir/stderr" || fail "$1: missing failure banner for $j"
      ! grep -qF "output from $j" "$case_dir/stdout" || fail "$1: failing job $j leaked to stdout"
    else
      grep -qF "output from $j" "$case_dir/stdout" || fail "$1: missing passing job output on stdout for $j"
    fi
  done

  if [ -z "$fail_shard" ] && [ -s "$case_dir/stderr" ]; then
    fail "$1: expected empty stderr on passing run, got: $(cat "$case_dir/stderr")"
  fi
}

run_queue_case failing daemon-2 1
run_queue_case passing "" 0

run_serial_attn_case() {
  local case_dir="$work/serial-attn"
  mkdir -p "$case_dir/gocache" "$case_dir/active"
  cp "$work/fake-test-history.sh" "$case_dir/fake-test-history.sh"
  mkfifo "$case_dir/started.fifo"
  local jobs=(attn-1 attn-2 daemon-1 daemon-2)
  local j
  for j in "${jobs[@]}"; do
    mkfifo "$case_dir/release-$j.fifo"
  done

  (
    exec 3>"$case_dir/started.fifo"
    CI=true \
    FAKE_WORK="$case_dir" \
    ATTN_GO_TEST_SHARDS=4 \
    ATTN_GO_TEST_MAX_JOBS=2 \
    ATTN_GO_TEST_SERIAL_ATTN=1 \
    PATH="$work/bin:$PATH" \
      bash "$root/scripts/test-go.sh" \
        --job attn-1 --job attn-2 --job daemon-1 --job daemon-2 \
        -short >"$case_dir/stdout" 2>"$case_dir/stderr"
  ) &
  local runner_pid="$!"

  exec 5<"$case_dir/started.fifo"

  local j1="" j2="" j3="" j4=""
  IFS= read -r j1 <&5 || fail "serial-attn: missing first started job"
  IFS= read -r j2 <&5 || fail "serial-attn: missing second started job"
  case "$j1:$j2" in
    attn-1:daemon-1 | daemon-1:attn-1) ;;
    *) fail "serial-attn: expected attn-1 and daemon-1 to start first, got $j1 and $j2" ;;
  esac

  # Finishing daemon-1 while attn-1 is still running must start daemon-2, never attn-2.
  printf 'go\n' >"$case_dir/release-daemon-1.fifo"
  IFS= read -r j3 <&5 || fail "serial-attn: missing third started job"
  [ "$j3" = "daemon-2" ] || fail "serial-attn: expected daemon-2 while attn-1 runs, got $j3"
  [ -f "$case_dir/active/attn-1" ] || fail "serial-attn: expected attn-1 to still be running"

  # Only after attn-1 finishes may attn-2 start.
  printf 'go\n' >"$case_dir/release-attn-1.fifo"
  IFS= read -r j4 <&5 || fail "serial-attn: missing fourth started job"
  [ "$j4" = "attn-2" ] || fail "serial-attn: expected attn-2 after attn-1 finished, got $j4"

  printf 'go\n' >"$case_dir/release-daemon-2.fifo"
  printf 'go\n' >"$case_dir/release-attn-2.fifo"

  exec 5<&-
  wait "$runner_pid" || fail "serial-attn: expected exit 0"
  [ ! -s "$case_dir/stderr" ] || fail "serial-attn: unexpected stderr: $(cat "$case_dir/stderr")"
}

run_serial_attn_case

bad_status=0
CI=true ATTN_GO_TEST_MAX_JOBS=0 PATH="$work/bin:$PATH" bash "$root/scripts/test-go.sh" --job packages -short >"$work/bad.out" 2>"$work/bad.err" || bad_status=$?
[ "$bad_status" -eq 2 ] || fail "invalid ATTN_GO_TEST_MAX_JOBS expected exit 2, got $bad_status"
grep -qF "ATTN_GO_TEST_MAX_JOBS must be a positive integer" "$work/bad.err" || fail "missing ATTN_GO_TEST_MAX_JOBS validation error"

echo "PASS: scripts/test-go.sh bounded queue (max_jobs=2, 6 jobs, failing+passing+validation)"
