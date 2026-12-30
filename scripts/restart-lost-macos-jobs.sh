#!/usr/bin/env bash
#
# Start the macOS jobs of a completed run again that no runner picked up. A run
# with a job that ran and did not pass stays as it is.

set -euo pipefail

: "${GITHUB_REPOSITORY:?restart lost macOS jobs: GITHUB_REPOSITORY is required}"
: "${RUN_ID:?restart lost macOS jobs: RUN_ID is required}"
: "${RUN_ATTEMPT:?restart lost macOS jobs: RUN_ATTEMPT is required}"
: "${RUN_CREATED_AT:?restart lost macOS jobs: RUN_CREATED_AT is required}"

# 2026-12-19 to 26: of the jobs that started 15 to 60 min after a lost one, 49% got a runner. An attempt ends with
# its longest job: 16 to 140 min in the nightly runs of 22 to 27 December, which all lost jobs.
restart_hours=6

jobs_that_fail_after_another='["Full macOS run", "macOS acceptance", "Publish"]'

unmet="$(
  gh api --paginate \
    "repos/$GITHUB_REPOSITORY/actions/runs/$RUN_ID/attempts/$RUN_ATTEMPT/jobs?per_page=100" \
    --jq '.jobs[]
      | select(.conclusion | IN("success", "skipped") | not)
      | {name, ran: (.conclusion != "cancelled" or (.runner_name // "") != "")}' |
    jq -s --argjson after "$jobs_that_fail_after_another" 'map(select(.name | IN($after[]) | not))'
)"
names() { jq -r "[.[] | select($1).name] | join(\", \")" <<<"$unmet"; }
lost="$(names '.ran | not')"
failed="$(names .ran)"

if [ -z "$lost" ]; then
  echo "restart lost macOS jobs: a runner picked up every job of run $RUN_ID"
  exit 0
fi
if [ -n "$failed" ]; then
  echo "restart lost macOS jobs: run $RUN_ID stays red, because $failed ran and did not pass; no runner picked up $lost"
  exit 0
fi
if jq -en --arg created "$RUN_CREATED_AT" --argjson hours "$restart_hours" \
  'now - ($created | fromdateiso8601) > $hours * 3600' >/dev/null; then
  echo "::warning title=macOS jobs without a runner::No runner picked up $lost in $restart_hours hours."
  exit 0
fi

gh run rerun "$RUN_ID" --failed --repo "$GITHUB_REPOSITORY"
echo "restart lost macOS jobs: started $lost of run $RUN_ID again after attempt $RUN_ATTEMPT"
