#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin" "$work/tmp"

cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
  'workflow run') printf '%s\n' "$*" >>"$FAKE_RUNS" ;;
  'run list')
    commit="$(git ls-remote origin "refs/heads/$6" | cut -f1)"
    [ -z "$commit" ] || echo "77 $commit"
    ;;
  'run view') echo "$FAKE_RUN_STATUS" ;;
  'repo view') echo example/attn ;;
  'run cancel' | 'release view' | 'api repos/example/attn/git/matching-refs/tags/'*) ;;
  'api --paginate') printf '%s' "$FAKE_READY" ;;
  'api repos/example/attn/releases') echo 5 ;;
  'api --method') printf '%s\n' "$*" >>"$FAKE_PUBLISHED" ;;
  *) echo "unexpected gh command: $*" >&2; exit 2 ;;
esac
EOF
cat >"$work/bin/attn" <<'EOF'
#!/usr/bin/env bash
echo 'no garden here' >&2
exit 1
EOF
cat >"$work/bin/claude" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
cat >"$FAKE_CLAUDE_INPUT"
[ -z "${FAKE_CLAUDE_FAILS:-}" ] || { echo 'the writer failed' >&2; exit 1; }
printf 'Here is the section.\n## [%s]\n\n### Added\n- **What this release brings.** More.\n' "$(date +%Y-%m-%d)"
EOF
cat >"$work/bin/land" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[ -z "${FAKE_LAND_FAILS:-}" ] || { echo 'the gate failed' >&2; exit 1; }
git push --quiet origin HEAD:main
EOF
cat >"$work/bin/uname" <<'EOF'
#!/usr/bin/env bash
echo "$FAKE_SYSTEM"
EOF
chmod +x "$work/bin/"*
export PATH="$work/bin:$PATH" TMPDIR="$work/tmp"
export FAKE_RUNS="$work/runs" FAKE_CLAUDE_INPUT="$work/claude-input" FAKE_PUBLISHED="$work/published" FAKE_MAC_TESTS="$work/mac-tests"
export FAKE_SYSTEM=Linux FAKE_READY='' FAKE_RUN_STATUS=in_progress

origin="$work/origin.git"
repo="$work/repo"
git init -q --bare -b main "$origin"
git init -q -b main "$repo"
git -C "$repo" config user.name 'Release Test'
git -C "$repo" config user.email 'release@example.com'
for path in go.mod go.sum cmd/release-train scripts/compile-changelog.sh; do
  mkdir -p "$repo/$(dirname "$path")"
  cp -R "$root/$path" "$repo/$path"
done

printf 'mac-checks:\n\tgit rev-parse HEAD >"$$FAKE_MAC_TESTS"\n\t[ -z "$$FAKE_MAC_TESTS_FAIL" ]\n\t[ -z "$$FAKE_REPLACED_BY" ] || git push -q --force origin "$$FAKE_REPLACED_BY:refs/heads/release/v0.3.0"\n' >"$repo/Makefile"

commit() {
  git -C "$repo" add -A
  git -C "$repo" commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}
printf '0.1.0\n' >"$repo/VERSION"
shipped="$(commit 'feat: shipped in 0.1.0')"
printf '# Changelog\n\n## [2026-01-01]\n\n- **The first release.**\n\n<!-- changelog-commits: ..%s -->\n' "$shipped" >"$repo/CHANGELOG.md"
printf '0.1.1\n' >"$repo/VERSION"
commit 'chore(release): prepare v0.1.1' >/dev/null
older="$(commit 'fix: older work')"
reviewed="$(commit 'feat: reviewed work')"
newest="$(commit 'feat: work that nobody reviewed')"
git -C "$repo" remote add origin "$origin"
git -C "$repo" push -q origin main "$reviewed:refs/heads/reviewed"

release() (cd "$repo" && "$root/scripts/release.sh" "$@" </dev/null)
on_origin() { git --git-dir="$origin" "$@"; }

fail() {
  echo "FAIL $*" >&2
  exit 1
}
says() { grep -Fq -- "$1" "$work/out" || { cat "$work/out" >&2; fail "it does not say: $1"; }; }
refuses() {
  local why="$1"
  shift
  ! release "$@" >"$work/out" 2>&1 || fail "release $* passed, want: $why"
  says "$why"
  [ ! -s "$FAKE_RUNS" ] || fail "release $* started a run"
}
starts() {
  : >"$FAKE_RUNS"
  release "$@" >"$work/out" 2>&1 || { cat "$work/out" >&2; fail "release $*"; }
}
started() { [ "$(cat "$FAKE_RUNS")" = "$1" ] || fail "started '$(cat "$FAKE_RUNS")', want '$1'"; }
leaves_nothing() {
  [ "$(git -C "$repo" worktree list | wc -l)" -eq 1 ] || fail "$1 left a worktree"
  [ -z "$(git -C "$repo" branch --list 'land-*')" ] || fail "$1 left a branch"
}
: >"$FAKE_RUNS"

refuses 'must look like v1.2.3' 0.2.0 --yes
refuses '--mac takes github, blacksmith, local or skip' v0.2.0 --mac cloud --yes
refuses 'needs a Mac' v0.2.0 --mac local --yes
refuses '--finish needs --mac local or --mac skip' v0.2.0 --finish
refuses 'no run of v0.2.0 is there to finish' v0.2.0 --finish --mac skip
refuses 'pass --yes' v0.2.0
refuses 'names no commit' v0.2.0 --commit nowhere --yes
on_origin tag v0.1.1 "$older"
refuses 'v0.1.1 is already released' v0.1.1 --yes
FAKE_CLAUDE_FAILS=1 refuses 'the writer failed' v0.2.0 --yes
leaves_nothing 'a release without notes'

starts v0.2.0 --dry-run
started ''
says "$(git -C "$repo" rev-parse --short "$reviewed") feat: reviewed work"
says '3 commits since the last release, 0 of them not reviewed'
says '1 newer commits of main'

starts v0.2.0 --rehearse --yes
started 'workflow run release.yml --ref rehearsal/v0.2.0 -f mac=github'
[ "$(on_origin rev-parse main)" = "$newest" ] || fail 'a rehearsal landed on main'

starts v0.2.0 --yes --mac blacksmith
started 'workflow run release.yml --ref release/v0.2.0 -f mac=blacksmith'
[ "$(on_origin rev-parse release/v0.2.0~1)" = "$reviewed" ] || fail 'the release does not take the newest reviewed commit'
[ "$(on_origin show release/v0.2.0:VERSION)" = 0.2.0 ] || fail 'the release has the wrong version'
grep -Fq 'fix: older work' "$FAKE_CLAUDE_INPUT" || fail 'the notes leave out work of the release'
! grep -Fq 'shipped in 0.1.0' "$FAKE_CLAUDE_INPUT" || fail 'the notes repeat a release'
! grep -Fq 'nobody reviewed' "$FAKE_CLAUDE_INPUT" || fail 'the notes hold work that the release does not'
[ "$(on_origin rev-parse main~1)" = "$newest" ] || fail 'the notes did not land on the newest main'
for path in VERSION CHANGELOG.md; do
  [ "$(on_origin show "main:$path")" = "$(on_origin show "release/v0.2.0:$path")" ] || fail "main has another $path than the release"
done
! on_origin show main:CHANGELOG.md | grep -Fq 'Here is the section.' || fail 'the notes hold what the writer said around them'
leaves_nothing 'a release'

starts v0.2.1 --yes --commit "$newest"
[ "$(on_origin rev-parse release/v0.2.1~1)" = "$newest" ] || fail 'the release does not take the commit it was given'
says '1 commits since the last release, 1 of them not reviewed'
for text in 'The first release.' "..$reviewed -->" "$reviewed..$newest -->"; do
  on_origin show release/v0.2.1:CHANGELOG.md | grep -Fq -- "$text" || fail "the changelog lost $text"
done

: >"$FAKE_RUNS"
refuses 'no commit since the last release' v0.2.2 --yes

git -C "$repo" pull -q --ff-only origin main
mkdir "$repo/changelog.d"
printf 'kind: fixed\nchange: One more thing works.\n' >"$repo/changelog.d/one-more.yaml"
commit 'fix: one more' >/dev/null
git -C "$repo" push -q origin main main:reviewed
: >"$FAKE_RUNS"
! FAKE_LAND_FAILS=1 release v0.2.2 --yes >"$work/out" 2>&1 || fail 'a failed landing passed'
started 'workflow run release.yml --ref release/v0.2.2 -f mac=github'
kept="$(sed -n 's/^release: .* Land them from \(.*\), as.*/\1/p' "$work/out")"
[ "$(cat "$kept/VERSION")" = 0.2.2 ] || fail 'a failed landing did not keep its worktree'

starts v0.2.2 --yes
[ "$(on_origin show main:VERSION)" = 0.2.2 ] || fail 'releasing again after a failed landing did not land'
grep -Fq 'One more thing works.' "$FAKE_CLAUDE_INPUT" || fail 'the notes leave out what an author wrote'
[ -z "$(on_origin ls-tree -r --name-only main changelog.d)" ] || fail 'main keeps notes that are released'

describe_by_hand() {
  { sed -n '1,2p' "$repo/CHANGELOG.md"; printf '## [2099-01-01]\n\n### Changed\n- **%s**\n\n---\n\n' "$1"; sed '1,2d' "$repo/CHANGELOG.md"; } >"$work/changelog"
  cp "$work/changelog" "$repo/CHANGELOG.md"
  commit "feat: $1" >/dev/null
}
git -C "$repo" pull -q --ff-only origin main
describe_by_hand 'Written before the pick.'
git -C "$repo" push -q origin main main:reviewed
describe_by_hand 'Written after the pick.'
git -C "$repo" push -q origin main
starts v0.2.3 --yes
grep -Fq -- '- **Written before the pick.**' "$FAKE_CLAUDE_INPUT" || fail 'the notes leave out what was written into the changelog by hand'
! grep -Fq 'Written after the pick.' "$FAKE_CLAUDE_INPUT" || fail 'the notes announce work that the release does not hold'
! on_origin show release/v0.2.3:CHANGELOG.md | grep -Fq 'Written after the pick.' || fail 'the changelog announces work that the release does not hold'
git -C "$repo" pull -q --ff-only origin main
git -C "$repo" push -q origin main:reviewed
starts v0.2.4 --yes
grep -Fq -- '- **Written after the pick.**' "$FAKE_CLAUDE_INPUT" || fail 'the next release lost what was written by hand after the pick'
! grep -Fq 'Written before the pick.' "$FAKE_CLAUDE_INPUT" || fail 'the next release repeats what was released'
for text in 'The first release.' "..$reviewed -->"; do
  on_origin show main:CHANGELOG.md | grep -Fq -- "$text" || fail "the changelog lost $text"
done

published() {
  grep -Fq "git/refs -f ref=refs/tags/$1 -f sha=$(on_origin rev-parse "release/$1")" "$FAKE_PUBLISHED" || fail "$1 has no tag"
  grep -Fq 'releases/5 -F draft=false' "$FAKE_PUBLISHED" || fail "$1 is not public"
  : >"$FAKE_PUBLISHED"
}
publishes_nothing() { [ ! -s "$FAKE_PUBLISHED" ] || fail "$1 published: $(cat "$FAKE_PUBLISHED")"; }
publishes_nothing 'a release that GitHub publishes'

export FAKE_SYSTEM=Darwin
git -C "$repo" pull -q --ff-only origin main
commit 'feat: work for a Mac at home' >/dev/null
git -C "$repo" push -q origin main main:reviewed
FAKE_READY=$'1 success\n' starts v0.3.0 --yes --mac local
started 'workflow run release.yml --ref release/v0.3.0 -f mac=local'
[ "$(cat "$FAKE_MAC_TESTS")" = "$(on_origin rev-parse release/v0.3.0)" ] || fail 'the Mac tested another commit than the release'
published v0.3.0

: >"$FAKE_RUNS"
FAKE_READY=$'1 success\n' FAKE_MAC_TESTS_FAIL=1 refuses 'did not pass, so v0.3.0 is not public' v0.3.0 --finish --mac local
FAKE_READY=$'1 success\n2 failure\n' refuses 'failed outside the Mac tests' v0.3.0 --finish --mac skip
FAKE_RUN_STATUS=completed refuses 'ended before' v0.3.0 --finish --mac skip
tested="$(on_origin rev-parse release/v0.3.0)"
FAKE_READY=$'1 success\n' FAKE_REPLACED_BY="$newest" refuses 'another release of v0.3.0 replaced this one' v0.3.0 --finish --mac local
git -C "$repo" push -q --force origin "$tested:refs/heads/release/v0.3.0"
publishes_nothing 'a release that cannot be finished'
FAKE_READY=$'1 failure\n2 success\n' starts v0.3.0 --finish --mac skip
started ''
published v0.3.0

echo "release: OK"
