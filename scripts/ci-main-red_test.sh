#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="$root/scripts/ci-main-red.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-ci-main-red-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
jq_filter=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jq) jq_filter="$2"; shift 2 ;;
    --event) event="$2"; shift 2 ;;
    --status) status="$2"; shift 2 ;;
    --workflow) workflow="$2"; shift 2 ;;
    view) run="$2"; shift 2 ;;
    */actions/runs/*/attempts/*/jobs\?*)
      run="${1#*/actions/runs/}"
      run="${run%%/*}"
      shift
      ;;
    *) shift ;;
  esac
done
runs="$FAKE_RUNS"
if [ -n "${run:-}" ]; then
  jq -r "$jq_filter" "$runs/$run.json"
else
  listing="$runs/$workflow-${event:-all}.json"
  [ -f "$listing" ] || listing="$runs/$workflow-all.json"
  [ -n "${status:-}" ] && [ -f "$runs/$workflow-${event:-all}-$status.json" ] &&
    listing="$runs/$workflow-${event:-all}-$status.json"
  if [ -f "$listing" ]; then cat "$listing"; else echo '[]'; fi |
    jq --arg event "${event:-}" --arg status "${status:-}" '
      map(.event //= $event | .status //= "completed"
        | .startedAt //= "2026-11-01T00:00:00Z" | .updatedAt //= .startedAt
        | select($event == "" or .event == $event)
        | select($status == "" or .status == $status))' |
    jq -r "${jq_filter:-.}"
fi
EOF
chmod +x "$work/bin/gh"
cat >"$work/bin/date" <<'EOF'
#!/usr/bin/env bash
echo "$FAKE_UTC_HOUR_MINUTE"
EOF
chmod +x "$work/bin/date"

fixture() {
  local name="$1"
  shift
  mkdir -p "$work/$name"
  while [ "$#" -gt 0 ]; do
    mkdir -p "$(dirname "$work/$name/$1")"
    printf '%s' "$2" >"$work/$name/$1.json"
    shift 2
  done
}

expect() {
  local name="$1" want_status="$2" want_out="$3" status=0 out
  out="$(FAKE_UTC_HOUR_MINUTE="${now:-2026-11-23T22 17}" FAKE_RUNS="$work/$name" PATH="$work/bin:$PATH" "$script" 2>"$work/$name.err")" || status=$?
  if [ "$status" != "$want_status" ] || [ "$out" != "$want_out" ]; then
    echo "FAIL $name: status $status, output '$out', stderr '$(cat "$work/$name.err")'; want status $want_status, output '$want_out'" >&2
    exit 1
  fi
}

fixture cancelled-with-failed-job \
  ci.yml-push '[
    {"databaseId":3,"attempt":1,"conclusion":"cancelled"},
    {"databaseId":2,"attempt":1,"conclusion":"cancelled"},
    {"databaseId":1,"attempt":1,"conclusion":"success"}
  ]' \
  3 '{"attempt":1,"conclusion":"cancelled","jobs":[]}' \
  2 '{"attempt":1,"conclusion":"cancelled","jobs":[{"conclusion":"success"},{"conclusion":"failure"},{"conclusion":"cancelled"}]}' \
  1 '{"attempt":1,"conclusion":"success","jobs":[]}'
expect cancelled-with-failed-job 0 "2 1
window 2026-11-23T22:00Z"

job() { # job <name> <conclusion> <minute it starts> <minute it ends>
  printf '{"name":"%s","conclusion":"%s","started_at":"2026-11-23T21:%s:00Z","completed_at":"2026-11-23T21:%s:00Z"}' "$@"
}
fixture verdict-of-a-cancelled-run \
  ci-macos.yml-push '[
    {"databaseId":14,"attempt":1,"conclusion":"cancelled"},
    {"databaseId":13,"attempt":1,"conclusion":"success"}
  ]' \
  14 "{\"jobs\":[$(job Changes success 01 02),$(job Native cancelled 02 06),$(job 'macOS acceptance' failure 07 08)]}"
expect verdict-of-a-cancelled-run 0 ""
fixture verdict-of-a-cancelled-run \
  14 "{\"jobs\":[$(job CLI failure 02 04),$(job Native cancelled 02 06),$(job 'macOS acceptance' failure 07 08)]}"
expect verdict-of-a-cancelled-run 0 "14 1
window 2026-11-23T22:00Z"

fixture failed-rerun ci.yml-push '[{"databaseId":7,"attempt":2,"conclusion":"failure"}]' \
  7 '{"attempt":2,"conclusion":"failure","jobs":[{"conclusion":"timed_out"}]}'
expect failed-rerun 0 "7 2
window 2026-11-23T22:00Z"
now="2026-11-23T22 29" expect failed-rerun 0 "7 2
window 2026-11-23T22:00Z"
now="2026-11-23T22 30" expect failed-rerun 0 "7 2
window 2026-11-23T22:30Z"
now="2026-11-23T23 05" expect failed-rerun 0 "7 2
window 2026-11-23T23:00Z"

fixture green-after-cancelled ci.yml-push '[{"databaseId":5,"attempt":1,"conclusion":"cancelled"},{"databaseId":4,"attempt":1,"conclusion":"success"}]' \
  5 '{"attempt":1,"conclusion":"cancelled","jobs":[{"conclusion":"success"},{"conclusion":"cancelled"}]}' \
  4 '{"attempt":1,"conclusion":"success","jobs":[{"conclusion":"success"}]}'
expect green-after-cancelled 0 ""
now="2026-11-23T22 30" expect green-after-cancelled 0 ""

fixture red-macos-push-beside-green-linux \
  ci.yml-push '[{"databaseId":21,"attempt":1,"conclusion":"success"}]' \
  ci-macos.yml-push '[{"databaseId":22,"attempt":1,"conclusion":"failure"}]' \
  21 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  22 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect red-macos-push-beside-green-linux 0 "22 1
window 2026-11-23T22:00Z"

fixture failures-a-status-filter-omits \
  ci-macos.yml-push '[
    {"databaseId":43,"status":"in_progress","attempt":1,"conclusion":""},
    {"databaseId":42,"status":"completed","attempt":1,"conclusion":"failure"},
    {"databaseId":41,"status":"completed","attempt":1,"conclusion":"success"}
  ]' \
  ci-macos.yml-push-completed '[{"databaseId":41,"status":"completed","attempt":1,"conclusion":"success"}]' \
  nightly.yml-all '[
    {"databaseId":53,"event":"schedule","status":"queued","attempt":1,"conclusion":""},
    {"databaseId":51,"event":"workflow_dispatch","status":"completed","attempt":1,"conclusion":"failure"},
    {"databaseId":50,"event":"schedule","status":"completed","attempt":1,"conclusion":"success"}
  ]' \
  nightly.yml-all-completed '[
    {"databaseId":50,"event":"schedule","status":"completed","attempt":1,"conclusion":"success"}
  ]' \
  ci.yml-push '[
    {"databaseId":52,"event":"push","status":"completed","attempt":1,"conclusion":"success"}
  ]' \
  42 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}' \
  51 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect failures-a-status-filter-omits 0 "51 1
42 1
window 2026-11-23T22:00Z"

fixture red-nightly-behind-green-pushes \
  ci.yml-push '[{"databaseId":9,"attempt":1,"conclusion":"success"}]' \
  ci-macos.yml-all '[
    {"databaseId":8,"event":"schedule","attempt":1,"conclusion":"failure"}
  ]' \
  9 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  8 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"success"},{"conclusion":"failure"}]}'
expect red-nightly-behind-green-pushes 0 "8 1
window 2026-11-23T22:00Z"

fixture red-ci-nightly-behind-green-pushes \
  ci.yml-push '[{"databaseId":31,"attempt":1,"conclusion":"success"}]' \
  nightly.yml-all '[
    {"databaseId":30,"event":"workflow_dispatch","attempt":1,"conclusion":"failure"}
  ]' \
  31 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  30 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect red-ci-nightly-behind-green-pushes 0 "30 1
window 2026-11-23T22:00Z"

fixture red-push-and-green-nightly \
  ci.yml-push '[{"databaseId":11,"attempt":1,"conclusion":"failure"}]' \
  ci-macos.yml-all '[
    {"databaseId":12,"event":"workflow_dispatch","attempt":1,"conclusion":"success"},
    {"databaseId":10,"event":"schedule","attempt":1,"conclusion":"success"}
  ]' \
  12 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  11 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}' \
  10 '{"attempt":1,"conclusion":"success","jobs":[]}'
expect red-push-and-green-nightly 0 "11 1
window 2026-11-23T22:00Z"

fixture red-in-every-stream \
  ci.yml-push '[{"databaseId":31,"attempt":1,"conclusion":"failure"}]' \
  ci-macos.yml-all '[{"databaseId":33,"event":"schedule","attempt":1,"conclusion":"failure"}]' \
  31 '{"attempt":1,"conclusion":"failure","jobs":[]}' \
  33 '{"attempt":1,"conclusion":"failure","jobs":[]}'
expect red-in-every-stream 0 "31 1
33 1
window 2026-11-23T22:00Z"

fixture recovered-in-every-stream \
  ci.yml-push '[{"databaseId":103,"attempt":1,"conclusion":"success"},{"databaseId":101,"attempt":2,"conclusion":"failure"}]' \
  nightly.yml-all '[
    {"databaseId":202,"event":"workflow_dispatch","attempt":1,"conclusion":"success"},
    {"databaseId":201,"event":"schedule","attempt":1,"conclusion":"cancelled"},
    {"databaseId":200,"event":"schedule","attempt":1,"conclusion":"cancelled"}
  ]' \
  ci-macos.yml-push '[{"databaseId":302,"attempt":1,"conclusion":"success"},{"databaseId":301,"attempt":1,"conclusion":"failure"}]' \
  ci-macos.yml-all '[
    {"databaseId":402,"event":"schedule","attempt":1,"conclusion":"success"},
    {"databaseId":401,"event":"workflow_dispatch","attempt":1,"conclusion":"timed_out"}
  ]' \
  103 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  101 '{"attempt":2,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}' \
  202 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  201 '{"attempt":1,"conclusion":"cancelled","jobs":[{"conclusion":"timed_out"},{"conclusion":"cancelled"}]}' \
  200 '{"attempt":1,"conclusion":"cancelled","jobs":[]}' \
  302 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  301 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}' \
  402 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  401 '{"attempt":1,"conclusion":"timed_out","jobs":[{"conclusion":"timed_out"}]}'
recovered="recovered 101 2
recovered 201 1
recovered 401 1
recovered 301 1"
expect recovered-in-every-stream 0 "$recovered"

fixture recovered-in-every-stream \
  ci.yml-push '[
    {"databaseId":104,"attempt":1,"conclusion":"success"},
    {"databaseId":103,"attempt":1,"conclusion":"success"},
    {"databaseId":101,"attempt":2,"conclusion":"failure"}
  ]' \
  104 '{"attempt":1,"conclusion":"success","jobs":[]}'
now="2026-11-23T22 30" expect recovered-in-every-stream 0 "$recovered"

fixture recovered-in-every-stream \
  ci.yml-push '[
    {"databaseId":105,"attempt":1,"conclusion":"failure"},
    {"databaseId":104,"attempt":1,"conclusion":"success"},
    {"databaseId":101,"attempt":2,"conclusion":"failure"}
  ]' \
  105 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect recovered-in-every-stream 0 "105 1
$recovered
window 2026-11-23T22:00Z"

fixture historical-jobs-unavailable \
  ci.yml-push '[
    {"databaseId":113,"attempt":1,"conclusion":"failure"},
    {"databaseId":112,"attempt":1,"conclusion":"success"},
    {"databaseId":111,"attempt":1,"conclusion":"cancelled"},
    {"databaseId":110,"attempt":1,"conclusion":"failure"}
  ]'
expect historical-jobs-unavailable 0 "113 1
recovered 110 1
window 2026-11-23T22:00Z"

fixture unacquired-macos-push-ahead-of-green \
  ci-macos.yml-push '[
    {"databaseId":71,"attempt":1,"conclusion":"failure"},
    {"databaseId":70,"attempt":1,"conclusion":"success"}
  ]' \
  71 '{"attempt":1,"conclusion":"failure","jobs":[
    {"name":"Changes","conclusion":"success","runner_name":"GitHub Actions 1000156678","steps":[{}]},
    {"name":"Native release preflight","conclusion":"cancelled","runner_name":"","steps":[]},
    {"name":"App acceptance macOS (native)","conclusion":"cancelled","runner_name":"","steps":[]},
    {"name":"Full macOS run","conclusion":"skipped","runner_name":null,"steps":[]},
    {"name":"macOS acceptance","conclusion":"success","runner_name":"GitHub Actions 1000156703","steps":[{}]}
  ]}' \
  70 '{"attempt":1,"conclusion":"success","jobs":[]}'
expect unacquired-macos-push-ahead-of-green 0 ""
now="2026-11-23T22 30" expect unacquired-macos-push-ahead-of-green 0 ""

fixture unacquired-macos-push-and-full \
  ci-macos.yml-push '[
    {"databaseId":72,"attempt":1,"conclusion":"failure"},
    {"databaseId":69,"attempt":1,"conclusion":"failure"}
  ]' \
  ci-macos.yml-all '[
    {"databaseId":73,"event":"schedule","attempt":1,"conclusion":"failure"}
  ]' \
  72 '{"attempt":1,"conclusion":"failure","jobs":[
    {"name":"Native release preflight","conclusion":"cancelled","runner_name":"","steps":[]},
    {"name":"App acceptance macOS (native)","conclusion":"cancelled","runner_name":"","steps":[]},
    {"name":"macOS acceptance","conclusion":"success","runner_name":"GitHub Actions 1000156703","steps":[{}]}
  ]}' \
  69 '{"attempt":1,"conclusion":"failure","jobs":[
    {"name":"Native","conclusion":"failure","runner_name":"GitHub Actions 1","steps":[{}]},
    {"name":"macOS acceptance","conclusion":"failure","runner_name":"GitHub Actions 2","steps":[{}]}
  ]}' \
  73 '{"attempt":1,"conclusion":"failure","jobs":[
    {"name":"App acceptance macOS (native)","conclusion":"cancelled","runner_name":"","steps":[]},
    {"name":"Full macOS run","conclusion":"failure","runner_name":"GitHub Actions 3","steps":[{}]}
  ]}'
expect unacquired-macos-push-and-full 0 "73 1
window 2026-11-23T22:00Z"

fixture startup-failure ci.yml-push '[
    {"databaseId":81,"attempt":1,"conclusion":"startup_failure"},
    {"databaseId":80,"attempt":1,"conclusion":"success"}
  ]' \
  81 '{"attempt":1,"conclusion":"startup_failure","jobs":[]}' \
  80 '{"attempt":1,"conclusion":"success","jobs":[]}'
expect startup-failure 0 "81 1
window 2026-11-23T22:00Z"

fixture undecided ci.yml-push '[{"databaseId":6,"attempt":1,"conclusion":"cancelled"}]' \
  6 '{"attempt":1,"conclusion":"cancelled","jobs":[]}'
expect undecided 1 ""
grep -q "listing_limit" "$work/undecided.err" || {
  echo "FAIL undecided: stderr does not name listing_limit: $(cat "$work/undecided.err")" >&2
  exit 1
}

fixture red-behind-an-undecided-track \
  ci.yml-push '[{"databaseId":61,"attempt":1,"conclusion":"cancelled"}]' \
  ci-macos.yml-push '[{"databaseId":62,"attempt":1,"conclusion":"failure"}]' \
  61 '{"attempt":1,"conclusion":"cancelled","jobs":[]}' \
  62 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect red-behind-an-undecided-track 0 "62 1
window 2026-11-23T22:00Z"

fixture red-behind-many-superseded-pushes \
  ci-macos.yml-push "$(jq -nc '[range(577; 500; -1) | {databaseId: ., attempt: 1, conclusion: "cancelled"}]
    + [{databaseId: 500, attempt: 1, conclusion: "failure"}]')" \
  500 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
for run in $(seq 501 577); do
  fixture red-behind-many-superseded-pushes "$run" '{"attempt":1,"conclusion":"cancelled","jobs":[]}'
done
expect red-behind-many-superseded-pushes 0 "500 1
window 2026-11-23T22:00Z"

limit="$(awk '$1 == "ci.yml" { print $2 }' "$root/scripts/check-limits")"
long_job() { # long_job <name> <hour it starts> <hour it ends>
  printf '{"name":"%s","conclusion":"success","started_at":"2026-11-23T%s:00:00Z","completed_at":"2026-11-23T%s:00:00Z"}' "$@"
}
fixture slow-runs \
  ci.yml-push '[
    {"databaseId":125,"attempt":1,"conclusion":"success","startedAt":"2026-11-23T14:00:00Z","updatedAt":"2026-11-23T18:00:00Z"},
    {"databaseId":126,"attempt":2,"conclusion":"success","startedAt":"2026-11-23T10:00:00Z","updatedAt":"2026-11-23T14:00:00Z"},
    {"databaseId":123,"attempt":1,"conclusion":"success","startedAt":"2026-11-23T01:00:00Z","updatedAt":"2026-11-23T10:00:00Z"},
    {"databaseId":122,"attempt":1,"conclusion":"cancelled","startedAt":"2026-11-23T00:00:00Z","updatedAt":"2026-11-23T09:00:00Z"},
    {"databaseId":121,"attempt":1,"conclusion":"success","startedAt":"2026-11-22T01:00:00Z","updatedAt":"2026-11-22T09:00:00Z"}
  ]' \
  125 "{\"jobs\":[$(long_job 'Daemon (1)' 14 18)]}" \
  126 "{\"jobs\":[$(long_job 'Passed in attempt 1' 02 09),$(long_job Programs 10 11),$(long_job 'Daemon (1)' 11 14)]}" \
  123 '{"jobs":[{"name":"Waited for the run before it","conclusion":"success","started_at":"2026-11-23T09:59:00Z","completed_at":"2026-11-23T10:00:00Z"}]}' \
  122 "{\"jobs\":[$(long_job 'Daemon (1)' 00 09)]}" \
  121 "{\"jobs\":[$(long_job 'Daemon (1)' 01 09)]}"
expect slow-runs 0 "slow 126 2 ci.yml took 240 min, limit $limit min, longest job Daemon (1): 180 min"

nightly_limit="$(awk '$1 == "nightly.yml" { print $2 }' "$root/scripts/check-limits")"
fixture eight-job-push-and-nightly \
  ci.yml-push '[
    {"databaseId":210,"attempt":1,"conclusion":"failure","startedAt":"2026-11-23T12:00:00Z","updatedAt":"2026-11-23T12:18:00Z"},
    {"databaseId":209,"attempt":1,"conclusion":"success","startedAt":"2026-11-23T11:00:00Z","updatedAt":"2026-11-23T11:18:00Z"}
  ]' \
  nightly.yml-all '[
    {"databaseId":211,"event":"schedule","attempt":1,"conclusion":"success","startedAt":"2026-11-23T03:00:00Z","updatedAt":"2026-11-23T04:00:00Z"}
  ]' \
  210 "{\"jobs\":[$(job Programs success 00 08),$(job 'Daemon (1)' success 08 17),$(job 'Daemon (2)' failure 08 17),$(job 'Daemon (3)' success 08 17),$(job 'Daemon (4)' success 08 17),$(job 'Rust crates' success 00 09),$(job App success 08 12),$(job Result failure 17 18)]}" \
  209 "{\"jobs\":[$(job Programs success 00 08),$(job 'Daemon (1)' success 08 17),$(job 'Daemon (2)' success 08 17),$(job 'Daemon (3)' success 08 17),$(job 'Daemon (4)' success 08 17),$(job 'Rust crates' success 00 09),$(job App success 08 12),$(job Result success 17 18)]}" \
  211 "{\"jobs\":[$(long_job 'Native / ubuntu-24.04 (app)' 03 04)]}"
expect eight-job-push-and-nightly 0 "210 1
window 2026-11-23T22:00Z
slow 211 1 nightly.yml took 60 min, limit $nightly_limit min, longest job Native / ubuntu-24.04 (app): 60 min"

fixture nightly-without-runs-and-old-ci-schedule-red \
  ci.yml-all '[
    {"databaseId":220,"event":"push","attempt":1,"conclusion":"success"},
    {"databaseId":219,"event":"schedule","attempt":1,"conclusion":"failure"}
  ]' \
  nightly.yml-all '[]' \
  220 '{"attempt":1,"conclusion":"success","jobs":[]}' \
  219 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect nightly-without-runs-and-old-ci-schedule-red 0 ""

fixture long-run-whose-jobs-cannot-be-read \
  ci.yml-push '[{"databaseId":131,"attempt":1,"conclusion":"success","startedAt":"2026-11-23T14:00:00Z","updatedAt":"2026-11-23T18:00:00Z"}]'
expect long-run-whose-jobs-cannot-be-read 1 ""
fixture long-run-whose-jobs-cannot-be-read \
  ci-macos.yml-push '[{"databaseId":132,"attempt":1,"conclusion":"failure"}]' \
  132 '{"attempt":1,"conclusion":"failure","jobs":[{"conclusion":"failure"}]}'
expect long-run-whose-jobs-cannot-be-read 0 "132 1
window 2026-11-23T22:00Z"

echo "ci-main-red: ok"
