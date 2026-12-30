#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo "usage: scripts/release-green-runs.sh (--commit | --release-commit) <ref>" >&2
  exit 2
}

fail() {
  echo "release-green-runs: $*" >&2
  exit 1
}

[ "$#" -eq 2 ] || usage
mode="$1"
ref="$2"
case "$mode" in --commit | --release-commit) ;; *) usage ;; esac

sha="$(git rev-parse --verify --quiet "${ref}^{commit}")" ||
  fail "$ref names no commit of this clone"

emit() {
  printf 'parent=%s\nreason=%s\nlinux_run=%s\nmacos_run=%s\n' "$1" "$2" "$3" "$4"
}

parent="$sha"
if [ "$mode" = --release-commit ]; then
  commit_obj="$(git cat-file -p "$sha")"
  parents=()
  while IFS= read -r p; do
    [ -n "$p" ] && parents+=("$p")
  done <<<"$(awk '/^$/ { exit } /^parent / { print $2 }' <<<"$commit_obj")"

  if [ "${#parents[@]}" -ne 1 ]; then
    emit "" "release commit has ${#parents[@]} parents" "" ""
    exit 0
  fi

  parent="${parents[0]}"
  git cat-file -e "${parent}^{commit}" 2>/dev/null ||
    fail "parent commit $parent is missing from this clone (checkout needs fetch-depth: 2)"

  diff_file="$(mktemp "${TMPDIR:-/tmp}/attn-release-diff.XXXXXX")"
  trap 'rm -f "$diff_file"' EXIT
  git diff -z --name-only --no-renames "$parent" "$sha" >"$diff_file"

  while IFS= read -r -d '' path; do
    case "$path" in
      CHANGELOG.md | VERSION | changelog.d/*) ;;
      *)
        emit "$parent" "release commit changes ${path//$'\n'/ }" "" ""
        exit 0
        ;;
    esac
  done <"$diff_file"
fi

repo="${GITHUB_REPOSITORY:-}"
[ -n "$repo" ] || repo='{owner}/{repo}'

linux_run="$(gh api "repos/${repo}/actions/workflows/ci.yml/runs?head_sha=${parent}&event=push&status=success&per_page=1" \
  --jq '.workflow_runs[0].html_url // ""')" ||
  fail "could not read ci.yml runs for $parent from GitHub"

macos_run="$(gh api "repos/${repo}/actions/workflows/ci-macos.yml/runs?head_sha=${parent}&status=success&per_page=100" \
  --jq '[.workflow_runs[] | select(.event == "schedule" or .event == "workflow_dispatch")][0].html_url // ""')" ||
  fail "could not read ci-macos.yml runs for $parent from GitHub"

emit "$parent" "" "$linux_run" "$macos_run"
