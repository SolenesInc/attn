#!/usr/bin/env bash
set -euo pipefail

batch_size=20
# Receipt 2026-12-24: over main's last 998 completed ci-macos.yml push runs, which every push started then, the longest stretch from one run that passed or failed a job to the next was 77 runs.
listing_limit=200
sheriff_takeover_minutes=30
found_red=""
undecided=""
job_conclusions_dir="$(mktemp -d "${TMPDIR:-/tmp}/attn-ci-main-red.XXXXXX")"
trap 'rm -rf "$job_conclusions_dir"' EXIT
limits="$(dirname "${BASH_SOURCE[0]}")/check-limits"
read -r hour minute < <(date -u '+%Y-%m-%dT%H %M')
today="${hour%T*}"
tracks=('ci.yml push' 'ci.yml full' 'ci-macos.yml every' 'fork-tests.yml push SolenesInc/rune')

report_failures() {
  local workflow="$1" kind="$2" repo="${3:-}" runs batch scanned=0 run attempt conclusion failed_run job_conclusions
  local fields=databaseId,attempt,status,conclusion,startedAt,updatedAt events event listing
  local row='[.databaseId, .attempt, .conclusion] | @tsv'
  local current="" passed_after=""
  case "$kind" in
    push) events=(push) ;;
    full) events=(schedule workflow_dispatch) ;;
    every) events=(push schedule workflow_dispatch) ;;
  esac
  listing="$(
    for event in "${events[@]}"; do
      GH_REPO="$repo" gh run list --workflow "$workflow" --branch main --event "$event" \
        --limit "$listing_limit" --json "$fields" || exit
    done
  )"
  printf '%s' "$listing" >"$job_conclusions_dir/$workflow-$kind"
  runs="$(
    jq -rs "[add[] | select(.status == \"completed\")] | sort_by(-.databaseId)[] | $row" \
      <<<"$listing"
  )"
  [ -n "$runs" ] || return 0
  while [ -z "$current" ]; do
    batch="$(sed -n "$((scanned + 1)),$((scanned + batch_size))p" <<<"$runs")"
    [ -n "$batch" ] || break
    scanned=$((scanned + batch_size))
    while IFS=$'\t' read -r run attempt conclusion; do
      [ "$conclusion" = success ] || fetch_job_conclusions "$run" "$attempt" "$conclusion" "$repo" &
    done <<<"$batch"
    wait
    while IFS=$'\t' read -r run attempt conclusion; do
      if [ "$conclusion" = success ]; then
        current="${current:-green}"
        passed_after=1
        continue
      fi
      if [ "$current" = red ] && [ -z "$passed_after" ]; then
        continue
      fi
      case "$conclusion" in
        failure|timed_out|startup_failure) failed_run=1 ;;
        *) failed_run="" ;;
      esac
      if [ -f "$job_conclusions_dir/$run" ]; then
        job_conclusions="$(<"$job_conclusions_dir/$run")"
      elif [ -n "$failed_run" ]; then
        job_conclusions=""
      else
        [ -n "$current" ] && continue
        return 1
      fi
      grep -qxE 'failure|timed_out' <<<"$job_conclusions" ||
        { [ -n "$failed_run" ] && [ -z "$job_conclusions" ]; } ||
        continue
      if [ -n "$passed_after" ]; then
        printf 'recovered %s%s %s\n' "${repo:+$repo }" "$run" "$attempt"
      elif [ -z "$current" ]; then
        printf '%s%s %s\n' "${repo:+$repo }" "$run" "$attempt"
        current=red
        found_red=1
      fi
    done <<<"$batch"
  done
  [ -n "$current" ] && return 0
  echo "ci-main-red: none of main's last $(wc -l <<<"$runs" | tr -d ' ') completed $kind $workflow runs${repo:+ in $repo} passed or failed a job; raise listing_limit in scripts/ci-main-red.sh" >&2
  undecided=1
}

fetch_job_conclusions() {
  local run="$1" attempt="$2" run_conclusion="$3" repo="$4" jobs
  if jobs="$(GH_REPO="$repo" gh api --paginate \
    "repos/{owner}/{repo}/actions/runs/$run/attempts/$attempt/jobs?per_page=100" \
    --jq '.jobs[]')"; then
    if [ "$run_conclusion" = cancelled ]; then
      jobs="$(jobs_started_before_the_cancel <<<"$jobs")"
    fi
    jq -r '.conclusion' <<<"$jobs" >"$job_conclusions_dir/$run"
  fi
}

jobs_started_before_the_cancel() {
  jq -s '(map(select(.conclusion == "cancelled") | .completed_at) | min) as $cancelled_at
    | .[] | select($cancelled_at == null or .started_at < $cancelled_at)'
}

report_over_limit() {
  local workflow="$1" kind="$2" repo="${3:-}" limit long_runs run attempt started time_taken
  limit="$(awk -v check="$workflow" '$1 == check { print $2 }' "$limits")"
  long_runs="$(
    jq -rs --arg today "$today" --argjson limit "$limit" '
      [add[]
        | select(.status == "completed" and (.conclusion | IN("cancelled", "skipped") | not))
        | select(.updatedAt | startswith($today))
        | select((.updatedAt | fromdate) - (.startedAt | fromdate) > $limit * 60)]
      | sort_by(.updatedAt)[] | [.databaseId, .attempt, .startedAt] | @tsv' \
      <"$job_conclusions_dir/$workflow-$kind"
  )" || return
  while IFS=$'\t' read -r run attempt started; do
    [ -n "$run" ] || continue
    time_taken="$(time_over_limit "$run" "$attempt" "$started" "$limit" "$repo")" || return
    [ -n "$time_taken" ] || continue
    printf 'slow %s%s %s %s %s\n' "${repo:+$repo }" "$run" "$attempt" "$workflow" "$time_taken"
    return
  done <<<"$long_runs"
}

time_over_limit() {
  local run="$1" attempt="$2" started="$3" limit="$4" repo="$5"
  GH_REPO="$repo" gh api --paginate "repos/{owner}/{repo}/actions/runs/$run/attempts/$attempt/jobs?per_page=100" \
    --jq '.jobs[] | select(.conclusion != "skipped" and .started_at and .completed_at)' |
    jq -rs --arg started "$started" --argjson limit "$limit" '
      map(select(.started_at >= $started) | {name, start: (.started_at | fromdate), end: (.completed_at | fromdate)})
      | select(length > 0)
      | ((map(.end) | max) - (map(.start) | min)) as $seconds
      | select($seconds > $limit * 60)
      | max_by(.end - .start) as $longest
      | "took \($seconds / 60 | ceil) min, limit \($limit) min, longest job \($longest.name): \(($longest.end - $longest.start) / 60 | ceil) min"'
}

for track in "${tracks[@]}"; do
  read -r workflow kind repo <<<"$track"
  report_failures "$workflow" "$kind" "$repo"
done

if [ -n "$found_red" ]; then
  printf 'window %s:%02dZ\n' "$hour" $((10#$minute / sheriff_takeover_minutes * sheriff_takeover_minutes))
fi
for track in "${tracks[@]}"; do
  read -r workflow kind repo <<<"$track"
  report_over_limit "$workflow" "$kind" "$repo" || {
    echo "ci-main-red: could not tell whether $workflow's $kind runs went over their limit" >&2
    undecided=1
  }
done
if [ -n "$undecided" ] && [ -z "$found_red" ]; then
  exit 1
fi
