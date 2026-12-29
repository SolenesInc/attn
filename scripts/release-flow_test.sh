#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$root/scripts/lib/release-fixture.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release-flow-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"

cat >"$work/bin/gh" <<'GH'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
filter=''
previous=''
for arg in "$@"; do
  if [[ "$previous" == --jq ]]; then
    filter="$arg"
  fi
  previous="$arg"
done
case "$args" in
  'auth status'*) ;;
  'repo view'*) printf 'example/attn\thttps://github.com/example/attn\n' ;;
  'pr create'*) echo 'https://github.com/example/attn/pull/1' ;;
  *'/pulls?state=open'*) ;;
  *'/check-runs?check_name=Acceptance'*) echo 'https://github.com/example/attn/actions/runs/1/job/1' ;;
  *'/actions/workflows/release.yml/runs?'*) ;;
  *'/actions/workflows/'*'/runs?'*)
    workflow="${args#*/actions/workflows/}"
    jq --arg workflow "${workflow%%/*}" '{workflow_runs: map(select(.workflow == $workflow))}' "$FAKE_RUNS" | jq -r "$filter"
    ;;
  *'/actions/runs/'*'/jobs?'*)
    id="${args#*/actions/runs/}"
    jq --argjson id "${id%%/*}" '{jobs: (.[] | select(.id == $id) | .jobs)}' "$FAKE_RUNS" | jq -r "$filter"
    ;;
  *'--method POST repos/example/attn/git/refs '*)
    ref="${args#* ref=}"
    sha="${args#* sha=}"
    git --git-dir="$FAKE_ORIGIN" update-ref "${ref%% *}" "${sha%% *}" ''
    ;;
  *'--method POST repos/example/attn/dispatches '*) echo "$args" >>"$FAKE_DISPATCHES" ;;
  *) echo "unexpected gh command: $args" >&2; exit 2 ;;
esac
GH
cat >"$work/bin/claude" <<'CLAUDE'
#!/usr/bin/env bash
prompt="$(cat)"
printf '## [%s]\n\n### Added\n- **Fixture release.**\n' "$(date +%Y-%m-%d)"
if [[ "$prompt" == *'already describes some of these changes'* ]]; then
  existing="${prompt#*already describes some of these changes}"
  grep '^- ' <<<"${existing%%Commits:*}"
fi
CLAUDE
printf '#!/usr/bin/env bash\nexit 1\n' >"$work/bin/attn"
chmod +x "$work/bin/"*

export PATH="$work/bin:$PATH"
export GITHUB_REPOSITORY=example/attn
export FAKE_RUNS="$work/runs.json"
export FAKE_ORIGIN="$work/origin.git"
export FAKE_DISPATCHES="$work/dispatches"
unset GITHUB_OUTPUT GITHUB_SHA
repo="$work/repo"
tag=v99.98.97

fail() {
  echo "release flow: $*" >&2
  exit 1
}

in_repo() (
  cd "$repo"
  "$@"
)

land() {
  echo "$1" >"$repo/$1.txt"
  git -C "$repo" add "$1.txt"
  git -C "$repo" commit -q -m "feat: $1"
  git -C "$repo" push -q origin main
}

review() {
  git --git-dir="$FAKE_ORIGIN" update-ref refs/heads/reviewed "$1"
}

runs() {
  local event="$1" branch="$2" sha="$3" macos="$4"
  jq -n --arg event "$event" --arg branch "$branch" --arg sha "$sha" --arg macos "$macos" '
    def run($id; $workflow; $conclusion; $jobs): {id: $id, workflow: $workflow, event: $event, head_branch: $branch,
      head_sha: $sha, status: "completed", conclusion: $conclusion, created_at: "2026-08-29T10:00:00Z", run_attempt: 1,
      html_url: "https://github.com/example/attn/actions/runs/\($id)",
      jobs: ($jobs | map({name: ., status: "completed", conclusion: $conclusion, html_url: "https://github.com/example/attn/job"}))};
    [run(42; "ci.yml"; "success"; ["Acceptance", "App acceptance"]), run(44; "ci-macos.yml"; $macos; ["Full macOS run"])]' >"$FAKE_RUNS"
}

expect_no_release() {
  in_repo "$root/scripts/release-after-acceptance.sh" >"$work/refused.out" 2>&1 || true
  if git --git-dir="$FAKE_ORIGIN" show-ref --verify --quiet "refs/tags/$tag" || [ -s "$FAKE_DISPATCHES" ]; then
    cat "$work/refused.out" >&2
    fail "$1 was released"
  fi
  if ! grep -Fq -- "$2" "$work/refused.out"; then
    cat "$work/refused.out" >&2
    fail "$1 was not refused with '$2'"
  fi
}

init_release_fixture "$root" "$repo"
git init -q --bare "$FAKE_ORIGIN"
git -C "$repo" remote add origin "$FAKE_ORIGIN"
printf 'version: 99.98.96\nmain_sha: %s\n' "$(git -C "$repo" rev-parse HEAD)" >"$repo/.github/release-candidate.yml"
git -C "$repo" commit -q -am 'chore(release): prepare v99.98.96'
: >"$FAKE_DISPATCHES"

land picked
picked="$(git -C "$repo" rev-parse HEAD)"
review "$picked"
in_repo "$root/scripts/release.sh" "$tag" >"$work/cut.out"
release="$(git --git-dir="$FAKE_ORIGIN" rev-parse "release/$tag")"
[ "$(git --git-dir="$FAKE_ORIGIN" rev-parse "$release^")" = "$picked" ] || fail "the candidate was not cut from the picked commit"

land later
later="$(git -C "$repo" rev-parse HEAD)"
git -C "$repo" fetch -q origin
git -C "$repo" merge -q --no-ff -m "Merge pull request #1 from example/release/$tag" "$release"
git -C "$repo" push -q origin main ":refs/heads/release/$tag"
merge="$(git -C "$repo" rev-parse HEAD)"

echo '[]' >"$FAKE_RUNS"
expect_no_release 'a release commit that CI never checked' "has no ci.yml push run on release/$tag"
runs pull_request "release/$tag" "$release" success
expect_no_release 'a release commit checked only as a merge with main' "has no ci.yml push run on release/$tag"
runs push "release/$tag" "$merge" success
expect_no_release 'a release commit whose merge commit is green' "has no ci.yml push run on release/$tag"
runs push "release/$tag" "$release" failure
expect_no_release 'a release commit with a red macOS run' 'ci-macos.yml run is completed/failure'

runs push "release/$tag" "$release" success
in_repo "$root/scripts/release-after-acceptance.sh" >"$work/released.out"
git -C "$repo" fetch -q --tags origin
tagged="$(git -C "$repo" rev-parse "$tag^{commit}")"
[ "$tagged" = "$release" ] || fail "$tag points to $tagged, not to the checked commit $release"
if git -C "$repo" merge-base --is-ancestor "$later" "$tag"; then
  fail "$tag contains the commit that landed after the pick"
fi
changed="$(git -C "$repo" diff --name-only "$picked" "$tag" | LC_ALL=C sort | tr '\n' ' ')"
[ "$changed" = '.github/release-candidate.yml CHANGELOG.md VERSION changelog.d/20990101-release-fixture.yaml ' ] ||
  fail "$tag changes $changed"
grep -Fq "client_payload[tag]=$tag" "$FAKE_DISPATCHES" || fail "$tag was not dispatched"
in_repo "$root/scripts/release-tag-gate.sh" "$tag" >"$work/gate.out"
grep -Fq "$tag is accepted at $release" "$work/gate.out"

[ "$(git -C "$repo" show origin/main:VERSION)" = 99.98.97 ] || fail 'main did not get the version'
git -C "$repo" show origin/main:CHANGELOG.md >"$work/main-changelog"
grep -Fq "..$picked -->" "$work/main-changelog" || fail 'main did not get the changelog'

review "$merge"
in_repo "$root/scripts/release.sh" v99.98.98 >"$work/next.out"
git --git-dir="$FAKE_ORIGIN" show release/v99.98.98:CHANGELOG.md >"$work/next-changelog"
grep -Fq "<!-- changelog-commits: $picked..$merge -->" "$work/next-changelog" ||
  fail 'the next changelog does not start at the picked commit'
git --git-dir="$FAKE_ORIGIN" merge-base --is-ancestor "$later" release/v99.98.98 || fail 'the next release misses the later commit'

count() {
  grep -Fc -- "$1" "$work/recut-changelog" || true
}

repo="$work/recut-repo"
FAKE_ORIGIN="$work/recut-origin.git"
init_release_fixture "$root" "$repo"
git init -q --bare "$FAKE_ORIGIN"
git -C "$repo" remote add origin "$FAKE_ORIGIN"
land first
first="$(git -C "$repo" rev-parse HEAD)"
first_marker="<!-- changelog-commits: $(git -C "$repo" rev-parse HEAD^)..$first -->"
land before-the-squash
write_top_section() {
  SECTION="$1" awk '/^## \[/ && !done { printf "%s\n\n", ENVIRON["SECTION"]; done = 1 } { print }' \
    "$repo/CHANGELOG.md" >"$work/with-section"
  cp "$work/with-section" "$repo/CHANGELOG.md"
}
write_top_section "## [2099-01-01]

### Added
- **In the unreleased changelog.**

$first_marker

---"
echo 99.98.97 >"$repo/VERSION"
printf 'version: 99.98.97\nmain_sha: %s\n' "$first" >"$repo/.github/release-candidate.yml"
git -C "$repo" commit -q -am "chore(release): prepare $tag (#1)"
git -C "$repo" push -q origin main
squash="$(git -C "$repo" rev-parse HEAD)"
: >"$FAKE_DISPATCHES"

runs push "release/$tag" "$squash" success
expect_no_release 'a squashed release' 'without a merge commit'
runs push main "$squash" success
expect_no_release 'a squashed release that is green on main' 'without a merge commit'
git -C "$repo" tag "$tag" "$squash"
if in_repo "$root/scripts/release-tag-gate.sh" "$tag" >"$work/squash-gate.out" 2>&1; then
  fail 'the tag gate accepted a squashed release'
fi
git -C "$repo" tag -d "$tag" >/dev/null

write_top_section '## [2099-01-02]

### Changed
- **Written by hand before the pick.**'
git -C "$repo" commit -q -am 'feat: describe a change by hand'
land after-the-squash
review "$(git -C "$repo" rev-parse HEAD)"
picked="$(git -C "$repo" rev-parse HEAD)"
in_repo "$root/scripts/release.sh" "$tag" >"$work/recut.out"
release="$(git --git-dir="$FAKE_ORIGIN" rev-parse "release/$tag")"
git --git-dir="$FAKE_ORIGIN" show "$release:CHANGELOG.md" >"$work/recut-changelog"
for once in "$first_marker" "<!-- changelog-commits: $first..$picked -->" \
  '**In the unreleased changelog.**' '**Written by hand before the pick.**'; do
  [ "$(count "$once")" = 1 ] || fail "the second cut has '$once' $(count "$once") times"
done
[ "$(count '## [2099-01-02]')" = 0 ] || fail 'the second cut kept the hand-written section beside its own'
runs push "release/$tag" "$release" success
CHECKED_SHA="$release" expect_no_release 'a candidate that is not merged' "release commit $release is not merged"

git -C "$repo" fetch -q origin
sed 's/before the pick/after the pick/' "$repo/CHANGELOG.md" >"$work/later-changelog"
cp "$work/later-changelog" "$repo/CHANGELOG.md"
git -C "$repo" commit -q -am 'feat: describe a later change by hand'
if git -C "$repo" merge -q --no-ff -m "Merge pull request #2 from example/release/$tag" "$release" >/dev/null 2>&1; then
  fail 'the later changelog entry did not conflict with the release'
fi
git -C "$repo" checkout -q --theirs CHANGELOG.md
write_top_section '## [2099-01-03]

### Changed
- **Written by hand after the pick.**'
git -C "$repo" add CHANGELOG.md
git -C "$repo" commit -q --no-edit
git -C "$repo" push -q origin main
CHECKED_SHA="$release" in_repo "$root/scripts/release-after-acceptance.sh" >"$work/recut-released.out"
tagged="$(git --git-dir="$FAKE_ORIGIN" rev-parse "refs/tags/$tag^{commit}")"
[ "$tagged" = "$release" ] || fail "the second cut tagged $tagged, not $release"
git -C "$repo" fetch -q --tags origin
in_repo "$root/scripts/release-tag-gate.sh" "$tag" >"$work/recut-gate.out"
! git -C "$repo" show "$tag:CHANGELOG.md" | grep -Fq 'after the pick' || fail 'the release describes a change that it does not contain'

echo "release flow: OK"
