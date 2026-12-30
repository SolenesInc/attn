#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
usage: scripts/release.sh vX.Y.Z [options]

Release attn: write the notes, start the run that checks, builds and publishes
the release, and land the notes and the version on main. main stays open.

  --commit <ref>  release this commit, not the newest reviewed one
  --mac <where>   where the Mac tests run:
                    github      GitHub's Macs, free (default)
                    blacksmith  Blacksmith's Macs, paid
                    local       this Mac, which then publishes
                    skip        nowhere
  --finish        publish the release that is running, without waiting for its
                  Mac tests; needs --mac local or --mac skip
  --rehearse      do all of it, but publish and land nothing
  --yes           start without asking
  --dry-run       print what would be released, and stop

docs/internal/making-a-release.md says what happens after the start.
USAGE
}

fail() {
  echo "release: $*" >&2
  exit 1
}

tag="" commit="" mac=github finish="" rehearse="" yes="" dry_run=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --commit) commit="${2:?release: --commit needs a commit}"; shift ;;
    --mac) mac="${2:?release: --mac needs github, blacksmith, local or skip}"; shift ;;
    --finish) finish=1 ;;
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
case "$mac" in github | blacksmith | local | skip) ;; *) fail "--mac takes github, blacksmith, local or skip, not $mac" ;; esac
[ "$mac" != local ] || [ "$(uname -s)" = Darwin ] || fail "--mac local needs a Mac, and this machine is none"
case "$finish/$mac" in 1/github | 1/blacksmith) fail "--finish needs --mac local or --mac skip" ;; esac
[ -z "$finish" ] || [ -z "$commit$rehearse$dry_run" ] || fail "--finish takes only --mac"
[ -n "$dry_run$yes$finish" ] || [ -t 0 ] || fail "nobody can answer here; pass --yes to start without asking"

for tool in git gh go claude land; do
  command -v "$tool" >/dev/null || fail "$tool is missing"
done

scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$scripts/lib/release-tag.sh"
cd "$(git rev-parse --show-toplevel)"

git fetch --quiet --no-tags origin main reviewed
require_remote_tag_absent origin "$tag" release "$tag is already released"

work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release.XXXXXX")"
release_tree="$work/release"
main_tree="$work/main"
clean_up() {
  git worktree remove --force "$release_tree" 2>/dev/null || true
  rmdir "$work" 2>/dev/null || true
}
trap clean_up EXIT

without_newest_release() {
  awk '
    function keep() { if (released && !dropped) dropped = 1; else printf "%s", section; section = ""; released = 0 }
    /^## \[/ { keep() }
    /^<!-- changelog-commits: / { released = 1 }
    { section = section $0 "\n" }
    END { keep() }'
}

run_mac_tests_here() {
  (cd "$release_tree" && CI=true make mac-checks) ||
    fail "the Mac tests did not pass, so $tag is not public. To publish it anyway: scripts/release.sh $tag --finish --mac skip"
}

newest_run() {
  gh run list --workflow release.yml --branch "release/$tag" --limit 1 --json databaseId,headSha \
    --jq '.[] | "\(.databaseId) \(.headSha)"'
}

release_head() {
  git ls-remote origin "refs/heads/release/$tag" | cut -f1
}

publish_from_here() {
  local sha="$1" run built ready repository
  echo "release: waiting for everything but the Mac tests"
  while true; do
    [ "$(release_head)" = "$sha" ] || fail "another release of $tag replaced this one"
    read -r run built <<<"$(newest_run)" || true
    if [ "$built" = "$sha" ]; then
      ready="$(gh api --paginate "repos/{owner}/{repo}/actions/runs/$run/jobs?filter=all&per_page=100" \
        --jq '.jobs[] | select(.name == "Everything but the Mac tests") | "\(.run_attempt) \(.conclusion // "running")"' | sort -n | tail -n 1)"
      case "${ready#* }" in
        success) break ;;
        "" | running)
          [ "$(gh run view "$run" --json status --jq .status)" != completed ] ||
            fail "run $run ended before its builds and Linux tests passed"
          ;;
        *) fail "run $run failed outside the Mac tests" ;;
      esac
    fi
    sleep 60
  done
  repository="$(gh repo view --json nameWithOwner --jq .nameWithOwner)"
  GITHUB_REPOSITORY="$repository" "$scripts/publish-release.sh" "$tag" "$sha"
  gh run cancel "$run" 2>/dev/null || true
}

if [ -n "$finish" ]; then
  sha="$(release_head)"
  [ -n "$sha" ] || fail "no run of $tag is there to finish"
  if [ "$mac" = local ]; then
    git fetch --quiet --no-tags origin "$sha"
    git worktree add --quiet --detach "$release_tree" "$sha"
    run_mac_tests_here
  fi
  publish_from_here "$sha"
  exit 0
fi

main="$(git rev-parse origin/main)"
sha="$(git rev-parse --verify --quiet "${commit:-$(git merge-base "$main" origin/reviewed)}^{commit}")" ||
  fail "$commit names no commit of this clone"

ci_status="$("$scripts/release-green-runs.sh" --commit "$sha")"
linux_run="$(sed -n 's/^linux_run=//p' <<<"$ci_status")"
macos_run="$(sed -n 's/^macos_run=//p' <<<"$ci_status")"

git worktree add --quiet --detach "$release_tree" "$sha"
if [ "$(git show "$main:VERSION")" = "${tag#v}" ]; then
  git show "$main:CHANGELOG.md" | without_newest_release >"$release_tree/CHANGELOG.md"
else
  git show "$main:CHANGELOG.md" >"$release_tree/CHANGELOG.md"
fi
marker="$(cd "$release_tree" && go run ./cmd/release-train notes range)"
range="$(sed -E 's/^.*commits: (.*) -->$/\1/; s/^\.\.//' <<<"$marker")"

if [ -n "$linux_run" ]; then
  linux_summary="green, will skip tests ($linux_run)"
else
  linux_summary="no green push run, will run the 8 jobs"
fi
case "$mac/${macos_run:+green}" in
  github/green | blacksmith/green) mac_summary="$mac, green Mac run, will skip tests ($macos_run)" ;;
  local/green) mac_summary="local, will run on this Mac (parent already green: $macos_run)" ;;
  skip/green) mac_summary="skip (parent already green: $macos_run)" ;;
  skip/) mac_summary="skip (no green Mac run)" ;;
  *) mac_summary="$mac, no green Mac run, will run on $mac" ;;
esac

echo "${rehearse:+Rehearsal of }$tag"
echo "  commit     $(git log -1 --format='%h %s' "$sha")"
echo "  brings     $(git rev-list --count --no-merges "$range") commits since the last release, $(git rev-list --count "origin/reviewed..$sha") of them not reviewed"
echo "  leaves     $(git rev-list --count --no-merges "$sha..$main") newer commits of main for the next release"
echo "  Linux CI   $linux_summary"
echo "  Mac tests  $mac_summary"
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
if [ -n "$rehearse" ]; then
  [ "$mac" != local ] || run_mac_tests_here
  exit 0
fi

landing="land-release-$tag-${work##*.}"
git worktree add --quiet -b "$landing" "$main_tree" "$main"
cp "$release_tree/CHANGELOG.md" "$main_tree/CHANGELOG.md"
commit_release_in "$main_tree"
mkdir -p "$main_tree/.land"
echo "attn $tag is on its way out. This landing brings its release notes and its version number to main; the release itself runs on its own branch, \`$branch\`." >"$main_tree/.land/note.md"
notes_landed=1
if (cd "$main_tree" && land --no-media "Release notes and a version number"); then
  git worktree remove --force "$main_tree"
  git branch --quiet -D "$landing"
else
  notes_landed=""
  echo "release: $tag goes on, but its notes are not on main yet. Land them from $main_tree, as land says above" >&2
fi

if [ "$mac" = local ]; then
  run_mac_tests_here
  publish_from_here "$(git -C "$release_tree" rev-parse HEAD)"
fi
[ -n "$notes_landed" ]
