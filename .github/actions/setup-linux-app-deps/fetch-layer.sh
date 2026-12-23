#!/usr/bin/env bash
# usage: fetch-layer.sh <artifact-name> <layer-dir>
# Prints state=missing, state=expiring or state=current for GITHUB_OUTPUT.
set -euo pipefail

name="$1"
layer="$2"

newest="$(gh api "repos/$GITHUB_REPOSITORY/actions/artifacts?name=$name&per_page=100" |
  jq -r --argjson this_run "$GITHUB_RUN_ID" '
    def from_this_run: .workflow_run.id == $this_run;
    def from_a_fork: .workflow_run.head_repository_id != .workflow_run.repository_id;
    def from_main: .workflow_run.head_branch == "main" and (from_a_fork | not);
    [.artifacts[] | select(.expired | not) | select(from_this_run or from_main)]
    | max_by(.expires_at) // empty
    | "\(.workflow_run.id) \(.expires_at)"')"

if [ -z "$newest" ]; then
  echo "no published apt layer named $name" >&2
  echo "state=missing"
  exit 0
fi

read -r run expires_at <<<"$newest"
echo "apt layer $name from run $run, expires $expires_at" >&2
gh run download "$run" --repo "$GITHUB_REPOSITORY" --name "$name" --dir "$layer" >&2

# main builds the app many times a day, so 30 of the 90 days is slack.
if [ "$(date -d "$expires_at" +%s)" -lt "$(date -d '+30 days' +%s)" ]; then
  echo "state=expiring"
else
  echo "state=current"
fi
