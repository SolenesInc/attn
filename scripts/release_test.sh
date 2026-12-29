#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
release_script="$root/scripts/release.sh"
source "$root/scripts/lib/release-fixture.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >>"$FAKE_GH_LOG"

case "$1 $2" in
  "auth status")
    exit 0
    ;;
  "repo view")
    printf '%s\n' $'example/attn\thttps://github.com/example/attn'
    ;;
  "api --paginate")
    if [[ "$*" != *'/pulls?state=open&base=main&per_page=100'* ]]; then
      echo "unexpected paginated API command: $*" >&2
      exit 2
    fi
    printf '%s' "${FAKE_ACTIVE_CANDIDATE:-}"
    ;;
  "api --method")
    args="$*"
    commit="${args#*commits/}"
    commit="${commit%%/*}"
    if [[ "${FAKE_ACCEPTANCE_MODE:-success}" != "missing" && " ${FAKE_ACCEPTANCE_RED:-} " != *" $commit "* ]]; then
      printf '%s\n' 'https://github.com/example/attn/actions/runs/42/job/7'
    fi
    ;;
  "pr create")
    body_file=""
    while [[ $# -gt 0 ]]; do
      if [[ "$1" == "--body-file" ]]; then
        body_file="$2"
        break
      fi
      shift
    done
    cp "$body_file" "$FAKE_PR_BODY"
    printf '%s\n' 'https://github.com/example/attn/pull/1'
    ;;
  *)
    echo "unexpected gh command: $*" >&2
    exit 2
    ;;
esac
EOF

cat >"$work/bin/attn" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[[ "$*" == "seed show seed-fixture --json" ]] || { echo "no seed $3" >&2; exit 1; }
printf '%s\n' '{"seed":{"title":"Candidate fixture seed","body":"","status":"harvested"},"notes":[]}'
EOF

cat >"$work/bin/claude" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ -n "${FAKE_CLAUDE_FAIL:-}" ]]; then
  echo 'changelog writer failed' >&2
  exit 1
fi
printf '%s\n' "$#" >"$FAKE_CLAUDE_ARGC"
cat >"$FAKE_CLAUDE_INPUT"
if [[ -n "${FAKE_CLAUDE_PREAMBLE:-}" ]]; then
  printf '%s\n' "$FAKE_CLAUDE_PREAMBLE"
fi
printf '## [%s]\n\n### Added\n- **Fixture release.** Candidate facts compiled.\n' \
  "$(date +%Y-%m-%d)"
EOF

chmod +x "$work/bin/gh" "$work/bin/attn" "$work/bin/claude"

setup_fixture() {
  local name="$1"
  fixture_origin="$work/${name}-origin.git"
  fixture_repo="$work/${name}-repo"

  git init -q --bare "$fixture_origin"
  init_release_fixture "$root" "$fixture_repo"
  printf 'version: 99.98.96\nmain_sha: %s\n' "$(git -C "$fixture_repo" rev-parse HEAD)" \
    >"$fixture_repo/.github/release-candidate.yml"
  git -C "$fixture_repo" add .github/release-candidate.yml
  git -C "$fixture_repo" commit -q -m 'chore(release): prepare v99.98.96'
  printf '%s\n' 'candidate fixture' >"$fixture_repo/candidate-fixture.txt"
  git -C "$fixture_repo" add candidate-fixture.txt
  git -C "$fixture_repo" commit -q -m 'feat(release): add candidate fixture' -m 'Attn-Seed: seed-fixture'
  git -C "$fixture_repo" remote add origin "$fixture_origin"
  git -C "$fixture_repo" push -q -u origin main
  git --git-dir="$fixture_origin" update-ref refs/heads/reviewed refs/heads/main
}

export PATH="$work/bin:$PATH"
export FAKE_GH_LOG="$work/gh.log"
export FAKE_PR_BODY="$work/pr-body.md"
export FAKE_CLAUDE_ARGC="$work/claude-argc.txt"
export FAKE_CLAUDE_INPUT="$work/claude-input.txt"
export FAKE_ACCEPTANCE_MODE=success
export FAKE_ACCEPTANCE_RED=
export FAKE_ACTIVE_CANDIDATE=

run_release() (
  cd "$fixture_repo"
  "$release_script" "$@"
)

expect_failure() {
  local expected="$1"
  shift
  if "$@" >"$work/failure.out" 2>&1; then
    echo "expected release preparation failure: $*" >&2
    exit 1
  fi
  if ! grep -Fq -- "$expected" "$work/failure.out"; then
    echo "failure did not contain '$expected':" >&2
    cat "$work/failure.out" >&2
    exit 1
  fi
}

setup_fixture default
default_repo="$fixture_repo"
default_origin="$fixture_origin"

git -C "$fixture_repo" switch -q -c feature
expect_failure 'run from the local main branch' run_release v99.98.97
git -C "$fixture_repo" switch -q main

printf '%s\n' dirty >"$fixture_repo/untracked.txt"
expect_failure 'working tree must be clean' run_release v99.98.97
rm "$fixture_repo/untracked.txt"

export FAKE_ACCEPTANCE_MODE=missing
expect_failure 'has green Acceptance' run_release v99.98.97
export FAKE_ACCEPTANCE_MODE=success

export FAKE_ACTIVE_CANDIDATE=$'release/v99.0.0\thttps://github.com/example/attn/pull/109'
expect_failure 'another release candidate is open' run_release v99.98.97
grep -Fq 'api --paginate --method GET repos/{owner}/{repo}/pulls?state=open&base=main&per_page=100' "$FAKE_GH_LOG"
export FAKE_ACTIVE_CANDIDATE=

git -C "$fixture_repo" tag v99.98.96
git -C "$fixture_repo" push -q origin refs/tags/v99.98.96
expect_failure 'tag v99.98.96 already exists' run_release v99.98.96
git --git-dir="$fixture_origin" update-ref -d refs/tags/v99.98.96
git -C "$fixture_repo" tag -d v99.98.96 >/dev/null

git clone -q --branch main "$fixture_origin" "$work/updater"
git -C "$work/updater" config user.name 'Release Test'
git -C "$work/updater" config user.email 'release@example.com'
printf '%s\n' later >"$work/updater/later.txt"
git -C "$work/updater" add later.txt
git -C "$work/updater" commit -q -m 'fix(release): move main'
git -C "$work/updater" push -q origin main
expect_failure 'local main is not origin/main' run_release v99.98.97
git -C "$fixture_repo" merge -q --ff-only origin/main

main_sha="$(git -C "$fixture_repo" rev-parse origin/main)"
reviewed_sha="$(git --git-dir="$fixture_origin" rev-parse reviewed)"
run_release v99.98.97 --dry-run >"$work/unreviewed-head.out"
grep -Fq "accepted main: $reviewed_sha" "$work/unreviewed-head.out"
git --git-dir="$fixture_origin" update-ref refs/heads/reviewed "$main_sha"

export FAKE_ACCEPTANCE_RED="$main_sha"
run_release v99.98.97 --dry-run >"$work/red-head.out"
grep -Fq "accepted main: $reviewed_sha" "$work/red-head.out"
export FAKE_ACCEPTANCE_RED=

git -C "$work/updater" pull -q --ff-only origin main
git -C "$work/updater" rm -q VERSION
git -C "$work/updater" commit -q -m 'chore: a source from before VERSION'
git -C "$work/updater" push -q origin main
git -C "$fixture_repo" fetch -q origin main
git -C "$fixture_repo" merge -q --ff-only origin/main
git --git-dir="$fixture_origin" update-ref refs/heads/reviewed "$(git -C "$fixture_repo" rev-parse HEAD)"
run_release v99.98.97 --dry-run >"$work/no-version-head.out"
grep -Fq "accepted main: $main_sha" "$work/no-version-head.out"
git -C "$work/updater" revert --no-edit HEAD >/dev/null
git -C "$work/updater" push -q origin main
git -C "$fixture_repo" fetch -q origin main
git -C "$fixture_repo" merge -q --ff-only origin/main
main_sha="$(git -C "$fixture_repo" rev-parse HEAD)"
git --git-dir="$fixture_origin" update-ref refs/heads/reviewed "$main_sha"

printf '%s\n' newer >"$work/updater/newer.txt"
git -C "$work/updater" add newer.txt
git -C "$work/updater" commit -q -m 'fix(release): move main past the reviewed commit'
git -C "$work/updater" push -q origin main
git -C "$fixture_repo" fetch -q origin main
git -C "$fixture_repo" merge -q --ff-only origin/main

# Historical tag drift must not block an unrelated candidate. Release
# preparation reads the requested remote tag and leaves local history alone.
git --git-dir="$fixture_origin" update-ref refs/tags/v90.0.0 "$main_sha~1"
git -C "$fixture_repo" tag -f v90.0.0 "$main_sha"
git -C "$fixture_repo" tag -f v99.98.97 "$main_sha"

run_release v99.98.97 --dry-run >"$work/dry-run.out"
grep -Fq "accepted main: $main_sha" "$work/dry-run.out"
grep -q 'would not merge, tag, or dispatch a release' "$work/dry-run.out"

export FAKE_CLAUDE_PREAMBLE='Here is the compiled changelog section.'
run_release v99.98.97 >"$work/success.out"
unset FAKE_CLAUDE_PREAMBLE
candidate_ref='refs/heads/release/v99.98.97'
candidate_sha="$(git --git-dir="$fixture_origin" rev-parse "$candidate_ref")"
manifest="$(git --git-dir="$fixture_origin" show "$candidate_ref:.github/release-candidate.yml")"
[[ "$manifest" == "$(printf 'version: 99.98.97\nmain_sha: %s' "$main_sha")" ]]
[[ "$(git --git-dir="$fixture_origin" rev-parse "$candidate_ref~1")" == "$main_sha" ]]
if git --git-dir="$fixture_origin" show "$candidate_ref:CHANGELOG.md" | grep -Fq 'Here is the compiled changelog section.'; then
  echo "candidate retained changelog writer preamble" >&2
  exit 1
fi
if git --git-dir="$fixture_origin" ls-tree -r --name-only "$candidate_ref" \
  -- changelog.d | grep -q '\.yaml$'; then
  echo "candidate retained changelog fragments" >&2
  exit 1
fi

grep -q 'pr create --base main --head release/v99.98.97' "$FAKE_GH_LOG"
if grep -Fq -- '--draft' "$FAKE_GH_LOG"; then
  echo "candidate opened as a draft" >&2
  exit 1
fi
for value in "$main_sha" "$candidate_sha" \
  'https://github.com/example/attn/actions/runs/42/job/7' \
  'compiled the commits since the last release' '--ref main' 'candidate_sha=' \
  '`Acceptance` and `Full macOS run` are green' 'Use a merge commit' 'ship with the next release'; do
  grep -Fq -- "$value" "$FAKE_PR_BODY"
done
if grep -Fq 'add candidate fixture' "$FAKE_PR_BODY"; then
  echo "candidate PR body repeated raw changelog inputs" >&2
  exit 1
fi
grep -Fq '=== seed seed-fixture: Candidate fixture seed [harvested]' "$FAKE_CLAUDE_INPUT"
grep -Fq 'feat(release): add candidate fixture' "$FAKE_CLAUDE_INPUT"
grep -Fq -- "..$main_sha -->" <<<"$(git --git-dir="$fixture_origin" show "$candidate_ref:CHANGELOG.md")"
[[ "$(<"$FAKE_CLAUDE_ARGC")" == "2" ]]
if grep -Eq '(^| )(pr merge|workflow run release)' "$FAKE_GH_LOG"; then
  echo "candidate preparation crossed a merge or release boundary" >&2
  exit 1
fi
[[ "$(git -C "$fixture_repo" branch --show-current)" == main ]]
[[ -z "$(git -C "$fixture_repo" status --porcelain)" ]]
[[ "$(git -C "$fixture_repo" worktree list | wc -l | tr -d ' ')" == 1 ]]
if git -C "$fixture_repo" show-ref --verify --quiet refs/heads/release/v99.98.97; then
  echo "candidate preparation left a local release branch behind" >&2
  exit 1
fi

git --git-dir="$fixture_origin" update-ref -d "$candidate_ref"
run_release v99.98.97 >"$work/retry.out"
git --git-dir="$fixture_origin" rev-parse --verify --quiet "$candidate_ref" >/dev/null

git --git-dir="$fixture_origin" update-ref -d "$candidate_ref"
export FAKE_CLAUDE_FAIL=1
expect_failure 'changelog writer failed' run_release v99.98.97
unset FAKE_CLAUDE_FAIL
[[ "$(git -C "$fixture_repo" branch --show-current)" == main ]]
[[ -z "$(git -C "$fixture_repo" status --porcelain)" ]]
[[ "$(git -C "$fixture_repo" worktree list | wc -l | tr -d ' ')" == 1 ]]

setup_fixture unreviewed-release
printf 'version: 99.98.97\nmain_sha: %s\n' "$(git -C "$fixture_repo" rev-parse HEAD~1)" \
  >"$fixture_repo/.github/release-candidate.yml"
git -C "$fixture_repo" add .github/release-candidate.yml
git -C "$fixture_repo" commit -q -m 'chore(release): prepare v99.98.97'
git -C "$fixture_repo" push -q origin main
expect_failure 'does not contain the merge of the previous release' run_release v99.98.98 --dry-run

merge_sha="$(git -C "$fixture_repo" rev-parse HEAD)"
git --git-dir="$fixture_origin" update-ref refs/heads/reviewed "$merge_sha"
export FAKE_ACCEPTANCE_RED="$merge_sha"
expect_failure 'no commit from the merge of the previous release' run_release v99.98.98 --dry-run
export FAKE_ACCEPTANCE_RED=

echo "release preparation: OK"
