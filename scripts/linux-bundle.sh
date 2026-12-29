#!/usr/bin/env bash
# The three Linux programs that Release Preflight built and checked, so that the release of the same commit takes them
# instead of compiling them again. They come with a bundle.json that says what they were built from.
set -euo pipefail

readonly usage="usage: linux-bundle.sh describe <amd64|arm64> <dir>
       linux-bundle.sh take <amd64|arm64> <dir> <commit> <run> <attempt>

describe writes <dir>/bundle.json for the attnd, attn and attn-pty-host in <dir>.
take     puts the bundle of a CI run into <dir>. <run> and <attempt> name the accepted run of <commit>, and the bundle
         is the one that the newest preflight up to that attempt uploaded. It fails, says why and leaves <dir> alone
         when that bundle is missing, expired, damaged, or built from another commit, a changed tree or other settings.
         It runs none of the programs."

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

case "${2:-}" in
  amd64) triple=x86_64-unknown-linux-gnu ;;
  arm64) triple=aarch64-unknown-linux-gnu ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
readonly arch="$2" dir="${3:?$usage}"
readonly programs=("attnd-linux-$arch" "attn-linux-$arch" "attn-pty-host-linux-$arch")

refuse() {
  echo "linux-bundle: no $arch bundle taken: $*" >&2
  exit 1
}

attnd_key() {
  bash "$root/scripts/lib/rust-build-store.sh" key rust-attnd --target "$triple"
}

attn_key() {
  bash "$root/scripts/lib/rust-build-store.sh" key attn --target "$triple"
}

sums() {
  (cd "$1" && sha256sum "${programs[@]}")
}

describe() {
  local identity
  identity="$("$dir/attnd-linux-$arch" --build-info-json)"
  jq -n --argjson identity "$identity" --arg arch "$arch" --arg attnd_key "$(attnd_key)" --arg attn_key "$(attn_key)" --arg sums "$(sums "$dir")" \
    --arg run "${GITHUB_RUN_ID:?}" --arg attempt "${GITHUB_RUN_ATTEMPT:?}" '{
      arch: $arch, run: $run, attempt: $attempt, attnd_key: $attnd_key, attn_key: $attn_key, sums: $sums,
      commit: $identity.gitCommit, source_fingerprint: $identity.sourceFingerprint
    }' >"$dir/bundle.json"
  cat "$dir/bundle.json"
}

expect() {
  local field="$1" want="$2" what="$3" got
  got="$(jq -r --arg field "$field" '.[$field] // "nothing"' "$work/bundle.json")" || refuse "its bundle.json is unreadable"
  [[ "$got" == "$want" ]] || refuse "its $what is $got, and this release needs $want"
}

take() {
  local commit="${1:?$usage}" run="${2:?$usage}" accepted="${3:?$usage}" newest attempt id expired key cli_key
  newest="$(gh api --paginate "repos/${GITHUB_REPOSITORY:?}/actions/runs/$run/artifacts?per_page=100" --jq '.artifacts[]
      | (.name | capture("^release-linux-'"$arch"'-attempt-(?<attempt>[0-9]+)$").attempt) as $attempt
      | select(($attempt | tonumber) <= '"$accepted"') | [$attempt, .id, .expired] | @tsv' | sort -n | tail -n 1)" ||
    refuse "the artifacts of run $run cannot be listed"
  [[ -n "$newest" ]] || refuse "run $run uploaded none up to attempt $accepted"
  IFS=$'\t' read -r attempt id expired <<<"$newest"
  [[ "$expired" == false ]] || refuse "the one of run $run, attempt $attempt, has expired"

  work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/linux-bundle.XXXXXX")"
  trap 'rm -rf "$work"' EXIT
  gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$id/zip" >"$work/bundle.zip" || refuse "its download failed"
  unzip -q "$work/bundle.zip" -d "$work" || refuse "its archive is damaged"

  key="$(attnd_key)" || refuse "the build key of this checkout cannot be computed"
  cli_key="$(attn_key)" || refuse "the build key of attn cannot be computed"
  expect arch "$arch" "architecture"
  expect run "$run" "run"
  expect attempt "$attempt" "attempt"
  expect commit "$commit" "commit"
  expect source_fingerprint "git:$commit" "source"
  expect attnd_key "$key" "build key of attnd"
  expect attn_key "$cli_key" "build key of attn"
  [[ "$(jq -r .sums "$work/bundle.json")" == "$(sums "$work")" ]] || refuse "its programs do not match its checksums"

  mkdir -p "$dir"
  for program in "${programs[@]}"; do
    chmod 755 "$work/$program"
    mv -f "$work/$program" "$dir/$program"
  done
  echo "linux-bundle: took the $arch programs that run $run, attempt $attempt, built from $commit"
}

case "$1" in
  describe) [[ $# -eq 3 ]] || { echo "$usage" >&2; exit 2; }; describe ;;
  take) [[ $# -eq 6 ]] || { echo "$usage" >&2; exit 2; }; take "${@:4}" ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
