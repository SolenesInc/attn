#!/usr/bin/env bash
set -euo pipefail

tag="${1:?usage: release-tag-gate.sh <vX.Y.Z>}"
script_root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if ! [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "release tag gate: invalid tag '$tag'" >&2
  exit 2
fi

: "${GITHUB_REPOSITORY:?release tag gate: GITHUB_REPOSITORY is required}"
for tool in gh git go; do
  command -v "$tool" >/dev/null || {
    echo "release tag gate: missing $tool" >&2
    exit 2
  }
done

root="$(git rev-parse --show-toplevel)"
cd "$root"
if ! git show-ref --verify --quiet "refs/tags/$tag"; then
  echo "release tag gate: tag $tag does not exist" >&2
  exit 1
fi

branch="release/$tag"
tag_sha="$(git rev-parse --verify "${tag}^{commit}")"
head_sha="$(git rev-parse --verify 'HEAD^{commit}')"
trusted_sha="${GITHUB_SHA:-$(git rev-parse --verify 'origin/main^{commit}')}"
if [[ "$head_sha" != "$trusted_sha" ]]; then
  echo "release tag gate: trusted checkout is $head_sha, expected $trusted_sha" >&2
  exit 1
fi

validated_tag="$(go run ./cmd/release-train release validate --head "$tag_sha" --main origin/main --reviewed origin/reviewed)"
if [[ "$validated_tag" != "$tag" ]]; then
  echo "release tag gate: manifest authorizes $validated_tag, not $tag" >&2
  exit 1
fi

if "$script_root/workflow-job-gate.sh" ci.yml "$tag_sha" push "$branch" 'App acceptance'; then
  echo "release tag gate: CI App acceptance is green for $tag_sha"
else
  "$script_root/workflow-job-gate.sh" \
    app-acceptance.yml "$tag_sha" workflow_dispatch main 'App acceptance'
  echo "release tag gate: manual App acceptance receipt is green for $tag_sha"
fi
accepted_file="$(mktemp)"
trap 'rm -f "$accepted_file"' EXIT
"$script_root/workflow-job-gate.sh" ci.yml "$tag_sha" push "$branch" Acceptance "$accepted_file"
read -r accepted_run accepted_attempt <"$accepted_file"
"$script_root/workflow-job-gate.sh" ci-macos.yml "$tag_sha" push "$branch" 'Full macOS run'

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  {
    echo "release_sha=$tag_sha"
    echo "accepted_run=$accepted_run"
    echo "accepted_attempt=$accepted_attempt"
  } >>"$GITHUB_OUTPUT"
fi
echo "release tag gate: $tag is accepted at $tag_sha by CI run $accepted_run, attempt $accepted_attempt"
