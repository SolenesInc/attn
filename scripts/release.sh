#!/usr/bin/env bash
set -euo pipefail

remote="${RELEASE_TRAIN_REMOTE:-origin}"

usage() {
  cat <<EOF
usage: $0 <version-tag> [--dry-run]
example: $0 v0.12.0

Cut release/vX.Y.Z from the newest ${remote}/main commit that has green
Acceptance, a VERSION file, and that ${remote}/reviewed contains, compile its changelog, bump versions, write the release manifest, and open a
PR to main.
CI checks the release commit on its branch. Once the PR is merged with a merge
commit and those checks are green, that commit is tagged and published. This
command never merges, tags, or starts a release.
EOF
}

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 2
fi

version_tag="$1"
shift
dry_run=0

if [[ ! "$version_tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "prepare release: version tag must look like v1.2.3" >&2
  exit 1
fi

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dry-run) dry_run=1 ;;
    *) usage >&2; exit 2 ;;
  esac
  shift
done

for command in git gh go; do
  if ! command -v "$command" >/dev/null 2>&1; then
    echo "prepare release: ${command} is required" >&2
    exit 1
  fi
done

root="$(git rev-parse --show-toplevel)"
script_root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$script_root/lib/release-tag.sh"
cd "$root"

if [[ -n "$(git status --porcelain)" ]]; then
  echo "prepare release: working tree must be clean" >&2
  exit 1
fi
if [[ "$(git branch --show-current)" != "main" ]]; then
  echo "prepare release: run from the local main branch" >&2
  exit 1
fi
if ! gh auth status >/dev/null 2>&1; then
  echo "prepare release: gh is not authenticated; run 'gh auth login'" >&2
  exit 1
fi

repo_info="$(gh repo view --json nameWithOwner,url --jq '[.nameWithOwner, .url] | @tsv')"
IFS=$'\t' read -r repo_name repo_url <<<"$repo_info"
if [[ -z "$repo_name" || -z "$repo_url" ]]; then
  echo "prepare release: could not resolve the GitHub repository" >&2
  exit 1
fi

echo "Fetching ${remote}/main and ${remote}/reviewed..."
git fetch --no-tags "$remote" main reviewed
current_main_sha="$(git rev-parse --verify "${remote}/main^{commit}")"
local_sha="$(git rev-parse --verify HEAD)"
release_branch="release/${version_tag}"

if [[ "$local_sha" != "$current_main_sha" ]]; then
  echo "prepare release: local main is not ${remote}/main" >&2
  echo "local:  ${local_sha}" >&2
  echo "remote: ${current_main_sha}" >&2
  echo "fast-forward main and run this again" >&2
  exit 1
fi
require_remote_tag_absent "$remote" "$version_tag" "prepare release" \
  "tag ${version_tag} already exists"
if git ls-remote --exit-code --heads "$remote" "$release_branch" >/dev/null 2>&1; then
  echo "prepare release: remote branch ${release_branch} already exists" >&2
  exit 1
fi

candidate_prs="$(bash "$script_root/open-release-candidates.sh")"
if [[ -n "$candidate_prs" ]]; then
  echo "prepare release: another release candidate is open:" >&2
  printf '  %s\n' "$candidate_prs" >&2
  exit 1
fi

reviewed_main_sha="$(git merge-base "${remote}/main" "${remote}/reviewed")"
manifest=.github/release-candidate.yml
current_manifest="$(git rev-parse "${remote}/main:${manifest}")"
if [[ "$current_manifest" != "$(git rev-parse "${reviewed_main_sha}:${manifest}")" ]]; then
  echo "prepare release: ${remote}/reviewed does not contain the merge of the previous release" >&2
  echo "reviewed: ${reviewed_main_sha}" >&2
  echo "run the review-main skill, or wait until reviewed contains it" >&2
  exit 1
fi
previous_release_sha="$(
  git show "${reviewed_main_sha}:${manifest}" |
    awk '$1 == "main_sha:" { print $2 }'
)"
main_sha=""
acceptance_url=""
for commit in $(git rev-list --first-parent "${previous_release_sha}..${reviewed_main_sha}"); do
  if [[ "$(git rev-parse --verify --quiet "${commit}:${manifest}")" != "$current_manifest" ]]; then
    break
  fi
  if ! git cat-file -e "${commit}:VERSION" 2>/dev/null; then
    continue
  fi
  acceptance_url="$(
    gh api --method GET \
      "repos/{owner}/{repo}/commits/${commit}/check-runs?check_name=Acceptance&filter=latest" \
      --jq '.check_runs | map(select(.name == "Acceptance" and .app.slug == "github-actions")) | sort_by(.started_at) | last | select(.status == "completed" and .conclusion == "success") | .html_url'
  )"
  if [[ -n "$acceptance_url" ]]; then
    main_sha="$commit"
    break
  fi
done
if [[ -z "$main_sha" ]]; then
  echo "prepare release: no commit from the merge of the previous release to ${reviewed_main_sha:0:12} has green Acceptance and the VERSION file the release train reads" >&2
  echo "run the review-main skill, or wait for a reviewed commit to pass Acceptance" >&2
  exit 1
fi

if [[ "$dry_run" -eq 1 ]]; then
  cat <<EOF
Release preparation dry run
- version: ${version_tag}
- accepted main: ${main_sha}
- acceptance: ${acceptance_url}
- branch: ${release_branch}
- would compile the changelog, update versions, write the manifest, and open a PR ready for review
- would not merge, tag, or dispatch a release
EOF
  exit 0
fi

for command in claude; do
  if ! command -v "$command" >/dev/null 2>&1; then
    echo "prepare release: ${command} is required" >&2
    exit 1
  fi
done

work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release-candidate.XXXXXX")"
prepare="$work/worktree"
cleanup() {
  git -C "$root" worktree remove --force "$prepare" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
body="$work/pr-body.md"
git worktree add -q --detach "$prepare" "$main_sha"
cd "$prepare"

echo "Cutting ${release_branch} from ${main_sha}..."
./scripts/compile-changelog.sh
go run ./cmd/release-train version set "$version_tag"
go run ./cmd/release-train version check "$version_tag"
go run ./cmd/release-train manifest write --version "$version_tag" --main "$main_sha"

git add -A CHANGELOG.md .github/release-candidate.yml VERSION
git commit -m "chore(release): prepare ${version_tag}"
candidate_sha="$(git rev-parse HEAD)"

echo "Rechecking release state before publishing..."
git fetch --no-tags "$remote" main
require_remote_tag_absent "$remote" "$version_tag" "prepare release" \
  "tag ${version_tag} appeared during preparation"
candidate_prs="$(bash "$script_root/open-release-candidates.sh")"
if [[ -n "$candidate_prs" ]]; then
  echo "prepare release: another candidate opened during preparation:" >&2
  printf '  %s\n' "$candidate_prs" >&2
  exit 1
fi

go run ./cmd/release-train candidate validate \
  --current-main "${remote}/main" \
  --reviewed "$reviewed_main_sha" \
  --head "$candidate_sha" \
  --tag-status absent \
  --other-open-candidates 0

cat >"$body" <<EOF
## TL;DR

Releases accepted \`main\` commit [\`${main_sha:0:12}\`](${repo_url}/commit/${main_sha}) as ${version_tag}. The release ships candidate head \`${candidate_sha:0:12}\` and nothing else. Merging this PR approves it.

## Release

| Field | Value |
| --- | --- |
| Version | \`${version_tag}\` |
| Accepted main | [\`${main_sha}\`](${repo_url}/commit/${main_sha}) |
| Main Acceptance | [green check](${acceptance_url}) |
| Candidate head | [\`${candidate_sha}\`](${repo_url}/commit/${candidate_sha}) |

\`main\` may keep moving while this PR is open. Changes that land after the accepted commit ship with the next release.

## What changed

- compiled the commits since the last release into \`CHANGELOG.md\`
- updated every committed app version to \`${version_tag}\`
- recorded the accepted main commit in \`.github/release-candidate.yml\`

## App acceptance

CI builds the packaged Linux app and runs the real-app serial matrix on this exact
candidate, on the push of \`${release_branch}\`. If that job cannot cover the
candidate, record a manual override:

\`\`\`bash
gh workflow run app-acceptance.yml \\
  --ref main \\
  -f candidate_sha=${candidate_sha} \\
  -f instance=<instance> \\
  -f scenarios='<scenarios run>' \\
  -f evidence='<recording URL or concise receipt>' \\
  -f outcome=passed
\`\`\`

A manual dispatch does not restart this candidate's CI run. Rerun the push run
of CI after recording the override.

## Merge

Merge once \`Acceptance\` and \`Full macOS run\` are green on \`${candidate_sha}\`.

- Use a merge commit. A squash or a rebase leaves the checked commit off \`main\`, and the release is refused.
- Do not update this branch from \`main\`. That adds other commits, and the release is refused.
EOF

echo "Pushing ${release_branch}..."
git push "$remote" "HEAD:refs/heads/${release_branch}"
pr_url="$(gh pr create --base main --head "$release_branch" \
  --title "chore(release): prepare ${version_tag}" --body-file "$body")"

echo "Opened release candidate ${pr_url}"
echo "Next: review the changelog, wait until Acceptance and Full macOS run are green, and merge with a merge commit."
echo "This command did not merge, tag, or start a release."
