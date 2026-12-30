#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
script="$root/scripts/release-green-runs.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release-green-runs-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bin"

cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[ "$1" = api ] || { echo "unexpected gh command: $*" >&2; exit 2; }
case "$2" in
  */actions/workflows/ci.yml/runs\?*)
    [ -z "${FAKE_CI_FAIL:-}" ] || { echo "gh: HTTP 500 Internal Server Error" >&2; exit 1; }
    jq -r "$4" <<<"$FAKE_CI_JSON"
    ;;
  */actions/workflows/ci-macos.yml/runs\?*)
    [ -z "${FAKE_MACOS_FAIL:-}" ] || { echo "gh: HTTP 503 Service Unavailable" >&2; exit 1; }
    jq -r "$4" <<<"$FAKE_MACOS_JSON"
    ;;
  *) echo "unexpected gh api endpoint: $2" >&2; exit 2 ;;
esac
EOF
chmod +x "$work/bin/gh"
export PATH="$work/bin:$PATH"

repo="$work/repo"
git init -q -b main "$repo"
git -C "$repo" config user.name 'Release Test'
git -C "$repo" config user.email 'release@example.com'

commit() {
  git -C "$repo" add -A
  git -C "$repo" commit -q --allow-empty -m "$1"
  git -C "$repo" rev-parse HEAD
}

printf '0.1.0\n' >"$repo/VERSION"
printf '# Changelog\n' >"$repo/CHANGELOG.md"
mkdir -p "$repo/changelog.d"
printf 'kind: added\nchange: Something.\n' >"$repo/changelog.d/item.yaml"
printf 'package main\n' >"$repo/main.go"
root_sha="$(commit 'init')"

printf 'package main\n// changed\n' >"$repo/main.go"
parent_sha="$(commit 'feat: work')"

printf '0.2.0\n' >"$repo/VERSION"
printf '# Changelog\n\n## [2026-01-01]\n' >"$repo/CHANGELOG.md"
rm -rf "$repo/changelog.d"
clean_sha="$(commit 'chore(release): prepare v0.2.0')"

git -C "$repo" checkout -q -b dirty "$parent_sha"
printf '0.2.0\n' >"$repo/VERSION"
printf 'package main\n// extra\n' >"$repo/main.go"
dirty_sha="$(commit 'chore(release): code change')"

git -C "$repo" checkout -q -b rename "$parent_sha"
git -C "$repo" mv -f main.go CHANGELOG.md
rename_sha="$(commit 'chore(release): rename into changelog')"

git -C "$repo" checkout -q -b side "$root_sha"
printf 'side\n' >"$repo/side.txt"
side_sha="$(commit 'side')"
git -C "$repo" checkout -q -b merged "$parent_sha"
git -C "$repo" merge -q --no-ff -m 'merge' "$side_sha"
merge_sha="$(git -C "$repo" rev-parse HEAD)"

fail() { echo "FAIL $*" >&2; exit 1; }
run_check() { (cd "$repo" && "$script" "$@") >"$work/out" 2>"$work/err"; }
expect() {
  local got
  got="$(sed -n "s/^${1}=//p" "$work/out")"
  [ "$got" = "$2" ] || { cat "$work/out" >&2; fail "$1='$got', want '$2'"; }
}

export FAKE_CI_JSON='{"workflow_runs":[{"event":"push","html_url":"https://example.test/runs/linux-1"}]}'
export FAKE_MACOS_JSON='{"workflow_runs":[{"event":"schedule","html_url":"https://example.test/runs/mac-1"}]}'
run_check --release-commit "$clean_sha"
expect parent "$parent_sha"
expect reason ""
expect linux_run "https://example.test/runs/linux-1"
expect macos_run "https://example.test/runs/mac-1"

run_check --commit "$parent_sha"
expect linux_run "https://example.test/runs/linux-1"
expect macos_run "https://example.test/runs/mac-1"

FAKE_CI_JSON='{"workflow_runs":[]}'
FAKE_MACOS_JSON='{"workflow_runs":[]}'
run_check --release-commit "$clean_sha"
expect linux_run ""
expect macos_run ""

FAKE_MACOS_JSON='{"workflow_runs":[{"event":"push","html_url":"https://example.test/runs/mac-push"}]}'
run_check --release-commit "$clean_sha"
expect macos_run ""

FAKE_MACOS_JSON='{"workflow_runs":[{"event":"push","html_url":"https://example.test/runs/mac-push"},{"event":"workflow_dispatch","html_url":"https://example.test/runs/mac-dispatch"}]}'
run_check --release-commit "$clean_sha"
expect macos_run "https://example.test/runs/mac-dispatch"

FAKE_CI_JSON='{"workflow_runs":[{"event":"push","html_url":"https://example.test/runs/linux-1"}]}'
run_check --release-commit "$dirty_sha"
expect linux_run ""
expect macos_run ""
grep -Fq 'main.go' "$work/out" || fail "dirty reason missing main.go"

run_check --release-commit "$rename_sha"
expect linux_run ""
expect macos_run ""
grep -Fq 'main.go' "$work/out" || fail "rename reason missing main.go"

for sha in "$root_sha" "$merge_sha"; do
  run_check --release-commit "$sha"
  expect linux_run ""
  expect macos_run ""
done

origin="$work/origin.git"
git clone -q --bare "$repo" "$origin"
git --git-dir="$origin" update-ref refs/heads/release "$clean_sha"
git clone -q --depth 2 --branch release "file://$origin" "$work/shallow2"
(cd "$work/shallow2" && "$script" --release-commit HEAD) >"$work/out" 2>"$work/err"
expect linux_run "https://example.test/runs/linux-1"

git clone -q --depth 1 --branch release "file://$origin" "$work/shallow1"
! (cd "$work/shallow1" && "$script" --release-commit HEAD) >"$work/out" 2>"$work/err" || fail "depth 1 should fail"
grep -Fq 'fetch-depth: 2' "$work/err" || fail "missing fetch-depth hint"

! FAKE_CI_FAIL=1 run_check --release-commit "$clean_sha" || fail "ci.yml API error should fail"
grep -Fq 'could not read ci.yml runs' "$work/err" || fail "missing ci.yml error"
! FAKE_MACOS_FAIL=1 run_check --release-commit "$clean_sha" || fail "ci-macos.yml API error should fail"
grep -Fq 'could not read ci-macos.yml runs' "$work/err" || fail "missing ci-macos.yml error"

echo "release-green-runs: OK"
