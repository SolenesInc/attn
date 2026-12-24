#!/usr/bin/env bash
# Fails when a binary shipped with attnd needs a newer glibc than attnd, which
# would leave machines that run attnd unable to start it. With --glibc, the
# limit is that glibc version instead of attnd's.
set -euo pipefail

readonly usage="usage: check-binary-glibc.sh ATTND_BINARY BINARY... | --glibc VERSION BINARY..."

highest_glibc() {
  local version
  version="$(objdump -T "$1" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1)"
  if [ -z "$version" ]; then
    echo "error: $1 has no GLIBC symbol references, so it cannot be compared" >&2
    exit 1
  fi
  printf '%s' "$version"
}

if [ "${1:-}" = --glibc ]; then
  limit="GLIBC_${2:?$usage}"
  label="glibc ${2}"
  than="$limit"
  fix="Link it against glibc ${2}, as rust-build-store.sh does for a --target build."
  shift 2
else
  limit="$(highest_glibc "${1:?$usage}")"
  label="attnd"
  than="attnd's $limit"
  fix="Build it with make build-linux-amd64 or build-linux-arm64, which link Rust against glibc 2.28."
  shift
fi
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }

for binary in "$@"; do
  binary_glibc="$(highest_glibc "$binary")"
  echo "$label: $limit  $binary: $binary_glibc"
  if [ "$(printf '%s\n%s\n' "$limit" "$binary_glibc" | sort -V | tail -1)" != "$limit" ]; then
    echo "error: $binary needs $binary_glibc, newer than $than, so it fails to start on machines that run attnd. $fix" >&2
    exit 1
  fi
done
