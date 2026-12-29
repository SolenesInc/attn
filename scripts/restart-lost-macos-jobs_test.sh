#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-restart-lost-macos-jobs-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "$1 $2" = 'run rerun' ]; then
  printf '%s\n' "$*" >>"$FAKE_RERUNS"
  exit 0
fi
[[ "$*" == *'/actions/runs/7/attempts/2/jobs?'* ]] || { echo "unexpected gh command: $*" >&2; exit 2; }
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jq) jq_filter="$2"; shift 2 ;;
    *) shift ;;
  esac
done
jq -c "$jq_filter" "$FAKE_JOBS"
EOF
chmod +x "$work/bin/gh"

export PATH="$work/bin:$PATH"
export GITHUB_REPOSITORY=example/attn
export RUN_ID=7
export RUN_ATTEMPT=2
export FAKE_JOBS="$work/jobs.json"
export FAKE_RERUNS="$work/reruns"

passed='{"name":"CLI / macos-15","conclusion":"success","runner_name":"GitHub Actions 1","labels":["macos-15"]}'
lost='{"name":"Native / macos-15","conclusion":"cancelled","runner_name":null,"labels":["macos-15"]}'
behind_lost='{"name":"PTY upgrade","conclusion":"skipped","runner_name":null,"labels":["macos-15"]}'
failed='{"name":"Rust / macos-15","conclusion":"failure","runner_name":"GitHub Actions 2","labels":["macos-15"]}'
timed_out='{"name":"Rust / macos-15","conclusion":"cancelled","runner_name":"GitHub Actions 2","labels":["macos-15"]}'
gate='{"name":"Full macOS run","conclusion":"failure","runner_name":"GitHub Actions 3","labels":["ubuntu-24.04"]}'

linux_failed='{"name":"Linux / Native / ubuntu-24.04 (app)","conclusion":"failure","runner_name":"GitHub Actions 4","labels":["ubuntu-24.04"]}'
blacksmith_lost='{"name":"macOS / Native / macos-15 (all)","conclusion":"cancelled","runner_name":"","labels":["blacksmith-6vcpu-macos-15"]}'
publish='{"name":"Publish","conclusion":"failure","runner_name":"GitHub Actions 5","labels":["ubuntu-24.04"]}'

created() { jq -nr --argjson minutes "$1" 'now - $minutes * 60 | floor | todate'; }

expect() {
  local name="$1" want="$2" age_minutes="$3" jobs="$4"
  printf '{"jobs":[%s]}' "$jobs" >"$FAKE_JOBS"
  : >"$FAKE_RERUNS"
  RUN_CREATED_AT="$(created "$age_minutes")" "$root/scripts/restart-lost-macos-jobs.sh" >"$work/out"
  if [ "$(cat "$FAKE_RERUNS")" != "$want" ]; then
    echo "FAIL $name: reran '$(cat "$FAKE_RERUNS")', want '$want'" >&2
    cat "$work/out" >&2
    exit 1
  fi
}

restart='run rerun 7 --failed --repo example/attn'
expect 'lost jobs start again' "$restart" 30 "$passed,$lost,$behind_lost,$gate"
expect 'lost jobs start again until six hours are over' "$restart" 355 "$lost,$gate"
expect 'lost jobs stay lost after six hours' '' 365 "$lost,$gate"
expect 'a failed job never starts again' '' 30 "$failed,$gate"
expect 'a failed job beside a lost one never starts again' '' 30 "$lost,$failed,$gate"
expect 'a job cancelled while it ran never starts again' '' 30 "$lost,$timed_out,$gate"
expect 'the lost jobs of a release start again' "$restart" 30 "$passed,$blacksmith_lost,$publish"
expect 'a release with a failed Linux job never starts again' '' 30 "$lost,$linux_failed,$publish"

echo "restart-lost-macos-jobs: ok"
