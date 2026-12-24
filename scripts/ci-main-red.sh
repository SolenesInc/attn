#!/usr/bin/env bash
set -euo pipefail

batch_size=20
# Receipt 2026-12-24: over main's last 998 completed ci-macos.yml push runs, the longest stretch from one run that passed or failed a job to the next was 77 runs.
listing_limit=200
sheriff_takeover_minutes=30
found_red=""
undecided=""
job_conclusions_dir="$(mktemp -d "${TMPDIR:-/tmp}/attn-ci-main-red.XXXXXX")"
trap 'rm -rf "$job_conclusions_dir"' EXIT

report_failures() {
  local workflow="$1" kind="$2" repo="${3:-}" runs batch scanned=0 run attempt conclusion failed_run job_conclusions
  local fields=databaseId,attempt,status,conclusion events event listing
  local row='[.databaseId, .attempt, .conclusion] | @tsv'
  local current="" passed_after=""
  if [ "$kind" = push ]; then
    events=(push)
  else
    events=(schedule workflow_dispatch)
  fi
  listing="$(
    for event in "${events[@]}"; do
      GH_REPO="$repo" gh run list --workflow "$workflow" --branch main --event "$event" \
        --limit "$listing_limit" --json "$fields" || exit
    done
  )"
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
      [ "$conclusion" = success ] || fetch_job_conclusions "$run" "$attempt" "$repo" &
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
  local run="$1" attempt="$2" repo="$3" conclusions
  if conclusions="$(GH_REPO="$repo" gh api --paginate \
    "repos/{owner}/{repo}/actions/runs/$run/attempts/$attempt/jobs?per_page=100" \
    --jq '.jobs[].conclusion')"; then
    printf '%s' "$conclusions" >"$job_conclusions_dir/$run"
  fi
}

report_failures ci.yml push
report_failures ci.yml full
report_failures ci-macos.yml push
report_failures ci-macos.yml full
report_failures fork-tests.yml push SolenesInc/rune

if [ -n "$found_red" ]; then
  read -r hour minute < <(date -u '+%Y-%m-%dT%H %M')
  printf 'window %s:%02dZ\n' "$hour" $((10#$minute / sheriff_takeover_minutes * sheriff_takeover_minutes))
fi
if [ -n "$undecided" ] && [ -z "$found_red" ]; then
  exit 1
fi
