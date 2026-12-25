#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-check-attnd-carries-sync-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

fail() {
  echo "check-attnd-carries-sync_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

check() { bash "$root/scripts/check-attnd-carries-sync.sh" "$@" >"$work/out" 2>&1; }
made_with() { printf 'program\0attn-notebook-sync sha256:%s\0' "$(printf '%s' "$1" | git hash-object --stdin | head -c 40)$(printf '0%.0s' {1..24})"; }

made_with one >"$work/whole"
printf 'attn-notebook-sync sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855' >"$work/empty"
printf 'the Go daemon' >"$work/go"

check "$work/whole" || fail "an attnd with the program was refused"
for binary in empty go missing; do
  if check "$work/whole" "$work/$binary"; then fail "$binary was accepted"; fi
  grep -qF "$work/$binary is no attnd" "$work/out" || fail "the refusal of $binary does not name it"
done
