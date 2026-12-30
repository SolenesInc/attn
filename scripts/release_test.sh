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
  'api --paginate')
    jq -Rn --arg name "$READY_JOB" '{jobs: ([{name: "Another job", run_attempt: 9, conclusion: "failure"}] +
      [inputs | split(" ") | {name: $name, run_attempt: (.[0] | tonumber), conclusion: (if .[1] == "running" then null else .[1] end)}])}' \
      "$FAKE_READY" | jq -r "$5"
    ;;
  'api repos/example/attn/releases') echo 5 ;;
  'api repos/'*'/actions/workflows/ci.yml/runs'*)
    [ -z "${FAKE_CI_API_FAIL:-}" ] || { echo 'gh: HTTP 500 Internal Server Error' >&2; exit 1; }
    sha="${2#*head_sha=}"; sha="${sha%%&*}"
    if [ -n "${FAKE_LINUX_GREEN_SHA:-}" ] && [ "$sha" = "$FAKE_LINUX_GREEN_SHA" ]; then
      jq -r "$4" <<<'{"workflow_runs":[{"event":"push","html_url":"https://example.test/runs/linux-101"}]}'
    else
      jq -r "$4" <<<'{"workflow_runs":[]}'
    fi
    ;;
  'api repos/'*'/actions/workflows/ci-macos.yml/runs'*)
    [ -z "${FAKE_MACOS_API_FAIL:-}" ] || { echo 'gh: HTTP 503 Service Unavailable' >&2; exit 1; }
    sha="${2#*head_sha=}"; sha="${sha%%&*}"
    if [ -n "${FAKE_MACOS_GREEN_SHA:-}" ] && [ "$sha" = "$FAKE_MACOS_GREEN_SHA" ]; then
      jq -r "$4" <<<'{"workflow_runs":[{"event":"schedule","html_url":"https://example.test/runs/macos-202"}]}'
    else
      jq -r "$4" <<<'{"workflow_runs":[]}'
    fi
    ;;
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
cat >"$work/bin/sleep" <<'EOF'
#!/usr/bin/env bash
[ ! -s "$FAKE_PUBLISHED" ] || { echo 'published before everything passed' >&2; exit 1; }
[ -s "$FAKE_READY_NEXT" ] || { echo 'waits for something that has happened' >&2; exit 1; }
mv "$FAKE_READY_NEXT" "$FAKE_READY"
EOF
chmod +x "$work/bin/"*
export PATH="$work/bin:$PATH" TMPDIR="$work/tmp"
export FAKE_RUNS="$work/runs" FAKE_CLAUDE_INPUT="$work/claude-input" FAKE_PUBLISHED="$work/published" FAKE_MAC_TESTS="$work/mac-tests"
export FAKE_SYSTEM=Linux FAKE_READY="$work/ready" FAKE_READY_NEXT="$work/ready-next" FAKE_RUN_STATUS=in_progress
READY_JOB="$(sed -n '/^  ready:$/,/^    name:/s/^    name: //p' "$root/.github/workflows/release.yml")"
export READY_JOB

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
FAKE_CI_API_FAIL=1 refuses 'could not read ci.yml runs' v0.2.0 --yes
leaves_nothing 'a release after a GitHub API error'
FAKE_MACOS_API_FAIL=1 refuses 'could not read ci-macos.yml runs' v0.2.0 --dry-run
leaves_nothing 'a dry-run after a GitHub API error'

starts v0.2.0 --dry-run
started ''
says "$(git -C "$repo" rev-parse --short "$reviewed") feat: reviewed work"
says '3 commits since the last release, 0 of them not reviewed'
says '1 newer commits of main'
says 'Linux CI   no green push run, will run the 8 jobs'
says 'Mac tests  github, no green Mac run, will run on github'

FAKE_LINUX_GREEN_SHA="$reviewed" FAKE_MACOS_GREEN_SHA="$reviewed" starts v0.2.0 --dry-run
started ''
says 'Linux CI   green, will skip tests (https://example.test/runs/linux-101)'
says 'Mac tests  github, green Mac run, will skip tests (https://example.test/runs/macos-202)'

FAKE_LINUX_GREEN_SHA="$reviewed" FAKE_MACOS_GREEN_SHA="$reviewed" starts v0.2.0 --dry-run --mac blacksmith
says 'Mac tests  blacksmith, green Mac run, will skip tests (https://example.test/runs/macos-202)'

FAKE_LINUX_GREEN_SHA="$reviewed" FAKE_MACOS_GREEN_SHA="$reviewed" FAKE_SYSTEM=Darwin starts v0.2.0 --dry-run --mac local
says 'Mac tests  local, will run on this Mac (parent already green: https://example.test/runs/macos-202)'

FAKE_LINUX_GREEN_SHA="$reviewed" FAKE_MACOS_GREEN_SHA="$reviewed" starts v0.2.0 --dry-run --mac skip
says 'Mac tests  skip (parent already green: https://example.test/runs/macos-202)'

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
! grep -Fq 'feat: reviewed work' "$FAKE_CLAUDE_INPUT" || fail 'the notes repeat the release before'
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

sections() { on_origin show main:CHANGELOG.md | grep -c '^## \['; }
before="$(sections)"
git -C "$repo" pull -q --ff-only origin main
commit 'fix: what stopped v0.2.4' >/dev/null
git -C "$repo" push -q origin main main:reviewed
starts v0.2.4 --yes
for text in 'Written after the pick.' 'fix: what stopped v0.2.4'; do
  grep -Fq -- "$text" "$FAKE_CLAUDE_INPUT" || fail "a version released again has notes without: $text"
done
[ "$(sections)" -eq "$before" ] || fail 'a version released again is in the changelog twice'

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
ready() { printf '%s\n' "$@" >"$FAKE_READY"; }
ready '1 running'
echo '1 success' >"$FAKE_READY_NEXT"
starts v0.3.0 --yes --mac local
[ ! -e "$FAKE_READY_NEXT" ] || fail 'v0.3.0 was published before everything but the Mac tests had passed'
started 'workflow run release.yml --ref release/v0.3.0 -f mac=local'
[ "$(cat "$FAKE_MAC_TESTS")" = "$(on_origin rev-parse release/v0.3.0)" ] || fail 'the Mac tested another commit than the release'
published v0.3.0

: >"$FAKE_RUNS"
FAKE_MAC_TESTS_FAIL=1 refuses 'did not pass, so v0.3.0 is not public' v0.3.0 --finish --mac local
ready '1 success' '2 failure'
refuses 'failed outside the Mac tests' v0.3.0 --finish --mac skip
: >"$FAKE_READY"
FAKE_RUN_STATUS=completed refuses 'ended before' v0.3.0 --finish --mac skip
tested="$(on_origin rev-parse release/v0.3.0)"
ready '1 success'
FAKE_REPLACED_BY="$newest" refuses 'another release of v0.3.0 replaced this one' v0.3.0 --finish --mac local
git -C "$repo" push -q --force origin "$tested:refs/heads/release/v0.3.0"
publishes_nothing 'a release that cannot be finished'
ready '1 failure' '2 success'
starts v0.3.0 --finish --mac skip
started ''
published v0.3.0

gate="$(awk '/- name: Require every check and every build/ { step = 1 } step && /^$/ { exit } script { print } step && /run: \|/ { script = 1 }' \
  "$root/.github/workflows/release.yml")"
while read -r mac everything_else mac_tests macos_run verdict; do
  [ "$macos_run" != - ] || macos_run=""
  got=refused
  ! READY="$everything_else" MAC="$mac" MAC_TESTS="$mac_tests" MACOS_RUN="$macos_run" bash -e <<<"$gate" >/dev/null || got=allowed
  [ "$got" = "$verdict" ] || fail "mac=$mac ready=$everything_else mac_tests=$mac_tests macos_run=$macos_run -> $got, want $verdict"
done <<'EOF'
github success success - allowed
github success skipped https://example.test/runs/mac allowed
github success failure - refused
github success skipped - refused
github success cancelled - refused
github failure success - refused
github skipped success - refused
blacksmith success success - allowed
blacksmith success skipped https://example.test/runs/mac allowed
blacksmith success failure - refused
blacksmith success skipped - refused
skip success skipped - allowed
skip failure skipped - refused
skip skipped skipped - refused
local success skipped - allowed
local failure skipped - refused
EOF

echo "release: OK"
