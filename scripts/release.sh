#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
usage: scripts/release.sh vX.Y.Z [options]

Release attn: write the notes, start the run that checks, builds and publishes
the release, and land the notes and the version on main. main stays open.

  --commit <ref>           release this commit, not the newest reviewed one
  --mac github|blacksmith  where the Mac tests run (default: github)
  --rehearse               do all of it, but publish and land nothing
  --yes                    start the run without asking
  --dry-run                print what would be released, and stop

docs/internal/making-a-release.md says what happens after the start.
USAGE
}

fail() {
  echo "release: $*" >&2
  exit 1
}

tag="" commit="" mac=github rehearse="" yes="" dry_run=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --commit) commit="${2:?release: --commit needs a commit}"; shift ;;
    --mac) mac="${2:?release: --mac needs github or blacksmith}"; shift ;;
    --rehearse) rehearse=1 ;;
    --yes) yes=1 ;;
    --dry-run) dry_run=1 ;;
    -h | --help) usage; exit 0 ;;
    -*) usage >&2; exit 2 ;;
    *) [ -z "$tag" ] || { usage >&2; exit 2; }; tag="$1" ;;
  esac
  shift
done
[ -n "$tag" ] || { usage >&2; exit 2; }
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail "the version must look like v1.2.3, not $tag"
case "$mac" in github | blacksmith) ;; *) fail "--mac takes github or blacksmith, not $mac" ;; esac
[ -n "$dry_run$yes" ] || [ -t 0 ] || fail "nobody can answer here; pass --yes to start without asking"

for tool in git gh go claude land; do
  command -v "$tool" >/dev/null || fail "$tool is missing"
done

source "$(dirname "${BASH_SOURCE[0]}")/lib/release-tag.sh"
cd "$(git rev-parse --show-toplevel)"

git fetch --quiet --no-tags origin main reviewed
require_remote_tag_absent origin "$tag" release "$tag is already released"
main="$(git rev-parse origin/main)"
sha="$(git rev-parse --verify --quiet "${commit:-$(git merge-base "$main" origin/reviewed)}^{commit}")" ||
  fail "$commit names no commit of this clone"

work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release.XXXXXX")"
release_tree="$work/release"
main_tree="$work/main"
clean_up() {
  git worktree remove --force "$release_tree" 2>/dev/null || true
  rmdir "$work" 2>/dev/null || true
}
trap clean_up EXIT

git worktree add --quiet --detach "$release_tree" "$sha"
git show "$main:CHANGELOG.md" >"$release_tree/CHANGELOG.md"
marker="$(cd "$release_tree" && go run ./cmd/release-train notes range)"
range="$(sed -E 's/^.*commits: (.*) -->$/\1/; s/^\.\.//' <<<"$marker")"

echo "${rehearse:+Rehearsal of }$tag"
echo "  commit     $(git log -1 --format='%h %s' "$sha")"
echo "  brings     $(git rev-list --count --no-merges "$range") commits since the last release, $(git rev-list --count "origin/reviewed..$sha") of them not reviewed"
echo "  leaves     $(git rev-list --count --no-merges "$sha..$main") newer commits of main for the next release"
echo "  Mac tests  $mac"
[ -z "$dry_run" ] || exit 0

(cd "$release_tree" && ./scripts/compile-changelog.sh)
while [ -z "$yes" ]; do
  awk '/^## \[/ { section++ } section == 1' "$release_tree/CHANGELOG.md"
  read -r -p "Start ${rehearse:+the rehearsal of }$tag with these notes? [y]es, [e]dit, [n]o: " answer
  case "$answer" in
    y | yes) yes=1 ;;
    e | edit) "${EDITOR:-vi}" "$release_tree/CHANGELOG.md" ;;
    n | no) echo "release: nothing was started"; exit 0 ;;
  esac
done

commit_release_in() {
  printf '%s\n' "${tag#v}" >"$1/VERSION"
  git -C "$1" add CHANGELOG.md VERSION
  git -C "$1" rm -rq --ignore-unmatch changelog.d
  git -C "$1" commit --quiet -m "chore(release): prepare $tag"
}

branch="release/$tag"
[ -z "$rehearse" ] || branch="rehearsal/$tag"
commit_release_in "$release_tree"
git -C "$release_tree" push --quiet --force origin "HEAD:refs/heads/$branch"
gh workflow run release.yml --ref "$branch" -f mac="$mac"
echo "release: $branch is running; see it with: gh run list --workflow release.yml --branch $branch"
[ -z "$rehearse" ] || exit 0

landing="land-release-$tag-${work##*.}"
git worktree add --quiet -b "$landing" "$main_tree" "$main"
cp "$release_tree/CHANGELOG.md" "$main_tree/CHANGELOG.md"
commit_release_in "$main_tree"
mkdir -p "$main_tree/.land"
echo "attn $tag is on its way out. This landing brings its release notes and its version number to main; the release itself runs on its own branch, \`$branch\`." >"$main_tree/.land/note.md"
if ! (cd "$main_tree" && land --no-media "Release notes and a version number"); then
  fail "$tag goes on, but its notes are not on main yet. Land them from $main_tree, as the message above says"
fi
git worktree remove --force "$main_tree"
git branch --quiet -D "$landing"
