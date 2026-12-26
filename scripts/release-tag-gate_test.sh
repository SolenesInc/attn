#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
gate="$root/scripts/release-tag-gate.sh"
source "$root/scripts/lib/release-fixture.sh"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-release-tag-gate-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/bin"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [[ "$1" == api ]] && [[ "$*" == *'/actions/workflows/app-acceptance.yml/runs?'* ]]; then
  if [[ "${FAKE_APP_MODE:-success}" != missing ]] && [[ "$*" =~ App\ acceptance\ ([0-9a-f]{40}) ]]; then
    printf '2026-08-29T10:00:00Z\t43\tApp acceptance %s\tcompleted\tsuccess\t%s\n' "${BASH_REMATCH[1]}" \
      'https://github.com/example/attn/actions/runs/43'
  fi
  exit 0
fi
if [[ "$1" == api ]] && [[ "$*" == *'/actions/workflows/ci.yml/runs?'* ]]; then
  if [[ "${FAKE_ACCEPTANCE_MODE:-success}" != missing ]]; then
    printf '2026-08-29T10:00:00Z\t42\t%s\tcompleted\tsuccess\t%s\t3\n' "$FAKE_ACCEPTANCE_SHA" \
      'https://github.com/example/attn/actions/runs/42'
  fi
  exit 0
fi
if [[ "$1 $2" == "api --paginate" ]] && [[ "$*" == *'/actions/runs/43/jobs?'* ]]; then
  printf '%s\t%s\t%s\n' completed success \
    'https://github.com/example/attn/actions/runs/43/job/8'
  exit 0
fi
if [[ "$1" == api ]] && [[ "$*" == *'/actions/workflows/ci-macos.yml/runs?'* ]]; then
  printf '2026-08-29T10:00:00Z\t44\t%s\tcompleted\tsuccess\t%s\n' "$FAKE_ACCEPTANCE_SHA" \
    'https://github.com/example/attn/actions/runs/44'
  exit 0
fi
if [[ "$1 $2" == "api --paginate" ]] && [[ "$*" == *'/actions/runs/44/jobs?'* ]] && \
  [[ "$*" == *'Full macOS run'* ]]; then
  if [[ "${FAKE_FULL_MACOS_MODE:-success}" == success ]]; then
    printf '%s\t%s\t%s\n' completed success \
      'https://github.com/example/attn/actions/runs/44/job/11'
  fi
  exit 0
fi
if [[ "$1 $2" == "api --paginate" ]] && [[ "$*" == *'/actions/runs/42/jobs?'* ]] && \
  [[ "$*" == *'App acceptance'* ]]; then
  if [[ "${FAKE_CI_APP_MODE:-missing}" == success ]]; then
    printf '%s\t%s\t%s\n' completed success \
      'https://github.com/example/attn/actions/runs/42/job/9'
  fi
  exit 0
fi
if [[ "$1 $2" == "api --paginate" ]] && [[ "$*" == *'/actions/runs/42/jobs?'* ]]; then
  printf '%s\t%s\t%s\n' "${FAKE_ACCEPTANCE_STATUS:-completed}" \
    "${FAKE_ACCEPTANCE_CONCLUSION:-success}" \
    'https://github.com/example/attn/actions/runs/42/job/7'
  exit 0
fi
echo "unexpected gh command: $*" >&2
exit 2
EOF
chmod +x "$work/bin/gh"

export PATH="$work/bin:$PATH"
export GITHUB_REPOSITORY=example/attn
export FAKE_ACCEPTANCE_MODE=success
export FAKE_ACCEPTANCE_STATUS=completed
export FAKE_ACCEPTANCE_CONCLUSION=success

repo="$work/repo"
init_release_fixture "$root" "$repo"
baseline_sha="$(git -C "$repo" rev-parse HEAD)"
marker="$(cd "$repo" && go run ./cmd/release-train notes range)"
printf '\n## [2099-01-01]\n\nNo changes users will notice.\n\n%s\n' "$marker" >>"$repo/CHANGELOG.md"
(cd "$repo" && go run ./cmd/release-train version set v99.98.97 >/dev/null)
cat >"$repo/.github/release-candidate.yml" <<EOF
version: 99.98.97
main_sha: $baseline_sha
EOF
git -C "$repo" add -A
git -C "$repo" commit -q -m 'chore(release): prepare v99.98.97'
accepted_sha="$(git -C "$repo" rev-parse HEAD)"
git -C "$repo" tag v99.98.97
git -C "$repo" update-ref refs/remotes/origin/main "$accepted_sha"
git -C "$repo" update-ref refs/remotes/origin/reviewed "$baseline_sha"
export FAKE_ACCEPTANCE_SHA="$accepted_sha"
export GITHUB_SHA="$accepted_sha"

expect_failure() {
  local expected="$1"
  shift
  if "$@" >"$work/failure.out" 2>&1; then
    echo "expected release tag gate failure: $*" >&2
    exit 1
  fi
  if ! grep -Fq "$expected" "$work/failure.out"; then
    echo "failure did not contain '$expected':" >&2
    cat "$work/failure.out" >&2
    exit 1
  fi
}

run_gate() (
  cd "$repo"
  "$gate" "$@"
)

export GITHUB_OUTPUT="$work/github-output"
expect_failure "reviewed $baseline_sha does not contain v99.98.97 at $accepted_sha" run_gate v99.98.97
grep -Fq "wait until reviewed reaches $accepted_sha" "$work/failure.out"
if [[ -s "$GITHUB_OUTPUT" ]]; then
  echo "an unreviewed tag produced a release SHA" >&2
  exit 1
fi
git -C "$repo" update-ref refs/remotes/origin/reviewed "$accepted_sha"
run_gate v99.98.97 >"$work/success.out"
grep -Fq 'v99.98.97 is accepted' "$work/success.out"
grep -Fq "release_sha=$accepted_sha" "$GITHUB_OUTPUT"
grep -Fxq 'accepted_run=42' "$GITHUB_OUTPUT"
grep -Fxq 'accepted_attempt=3' "$GITHUB_OUTPUT"

grep -Fq "manual App acceptance receipt is green for $accepted_sha" "$work/success.out"
export FAKE_APP_MODE=missing
expect_failure 'has no app-acceptance.yml workflow_dispatch run' run_gate v99.98.97
export FAKE_CI_APP_MODE=success
run_gate v99.98.97 >"$work/ci-app-acceptance.out"
grep -Fq "CI App acceptance is green for $accepted_sha" "$work/ci-app-acceptance.out"
export FAKE_CI_APP_MODE=missing
export FAKE_APP_MODE=success

export FAKE_ACCEPTANCE_CONCLUSION=failure
expect_failure 'Acceptance is completed/failure' run_gate v99.98.97
export FAKE_ACCEPTANCE_CONCLUSION=success

export FAKE_FULL_MACOS_MODE=missing
expect_failure "ci-macos.yml run 44 has 0 'Full macOS run' jobs" run_gate v99.98.97
export FAKE_FULL_MACOS_MODE=success

printf '%s\n' 'work after the release' >"$repo/later.txt"
git -C "$repo" add later.txt
git -C "$repo" commit -q -m 'feat: land work after the release commit'
later_sha="$(git -C "$repo" rev-parse HEAD)"
git -C "$repo" update-ref refs/remotes/origin/main "$later_sha"
git -C "$repo" update-ref refs/remotes/origin/reviewed "$later_sha"
export GITHUB_SHA="$later_sha"
run_gate v99.98.97 >"$work/main-moved.out"
grep -Fq "v99.98.97 is accepted at $accepted_sha" "$work/main-moved.out"

export GITHUB_SHA="$accepted_sha"
expect_failure 'trusted checkout is' run_gate v99.98.97
export GITHUB_SHA="$later_sha"

git -C "$repo" switch -q -c detached-release "$baseline_sha"
printf '%s\n' 'detached release' >"$repo/detached-release.txt"
git -C "$repo" add detached-release.txt
git -C "$repo" commit -q -m 'forge detached release'
git -C "$repo" tag v99.98.96
git -C "$repo" switch -q main
expect_failure 'which is not on main' run_gate v99.98.96

git -C "$repo" tag -f v99.98.97 "$later_sha" >/dev/null
export FAKE_ACCEPTANCE_SHA="$later_sha"
expect_failure 'is not a release commit' run_gate v99.98.97

(cd "$repo" && go run ./cmd/release-train version set v99.98.96 >/dev/null)
(cd "$repo" && go run ./cmd/release-train manifest write --version v99.98.97 --main "$later_sha" >/dev/null)
git -C "$repo" add VERSION .github/release-candidate.yml
git -C "$repo" commit -q -m 'forge release versions'
forged_sha="$(git -C "$repo" rev-parse HEAD)"
git -C "$repo" tag -f v99.98.97 "$forged_sha" >/dev/null
git -C "$repo" update-ref refs/remotes/origin/main "$forged_sha"
git -C "$repo" update-ref refs/remotes/origin/reviewed "$forged_sha"
export FAKE_ACCEPTANCE_SHA="$forged_sha"
export GITHUB_SHA="$forged_sha"
expect_failure 'expected 99.98.97' run_gate v99.98.97

validate_job="$(sed -n '/^  validate-tag:/,/^  macos-app:/p' "$root/.github/workflows/release.yml")"
grep -Fq 'actions: read' <<<"$validate_job"

echo "release tag gate: OK"
