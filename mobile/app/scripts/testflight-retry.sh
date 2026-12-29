#!/usr/bin/env bash
set -euo pipefail

# A drop takes 15 to 22 minutes, so 20 tries last at least 5 hours. The longest run of drops seen took 3 h 8 min (5 builds, 2026-12-23).
MAX_TRIES=20
BY_HAND="Start a build by hand with: gh workflow run testflight.yml"

upload="$(gh run view "${GITHUB_RUN_ID}" --json jobs \
  --jq '.jobs[] | select(.name == "Upload to TestFlight") | .databaseId')"
why="$(gh api "repos/{owner}/{repo}/check-runs/${upload}/annotations" \
  --jq '[.[] | select(.annotation_level == "failure") | .message] | join(" ")')"

case "${why}" in
  *"was not acquired by Runner"*) ;;
  *"higher priority waiting request"* | *"The run was canceled by"*)
    echo "no retry: ${why}" >&2
    exit 0
    ;;
  *)
    echo "gave_up=GitHub cancelled it (${why:-no reason given}). ${BY_HAND}"
    exit 0
    ;;
esac

newer="$(gh run list --workflow testflight.yml --json databaseId,status \
  --jq "[.[] | select(.databaseId > ${GITHUB_RUN_ID} and .status != \"completed\") | .databaseId] | first // empty")"
if [[ -n "${newer}" ]]; then
  echo "no retry: run ${newer} builds the newest main" >&2
  exit 0
fi

if ((TRY >= MAX_TRIES)); then
  echo "gave_up=GitHub dropped it ${TRY} times (${why}). ${BY_HAND}"
  exit 0
fi

echo "try ${TRY} of ${MAX_TRIES} was dropped: ${why}" >&2
gh workflow run testflight.yml --ref "${GITHUB_REF_NAME}" -f "try=$((TRY + 1))" >&2
