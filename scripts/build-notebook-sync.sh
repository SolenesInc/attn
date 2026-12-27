#!/usr/bin/env bash
set -euo pipefail

readonly usage="usage: scripts/build-notebook-sync.sh OUTPUT [--target x86_64-unknown-linux-gnu|aarch64-unknown-linux-gnu]

Builds attn-notebook-sync, the Go program that the Rust attnd carries and runs to
sync the Notebook. With --target it links against glibc 2.28, like the Rust
binaries for outposts. It always needs cgo: without it the engine has another
SQLite driver, and on macOS no FSEvents."

[[ $# -eq 1 || ( $# -eq 3 && "$2" == --target ) ]] || { echo "$usage" >&2; exit 2; }
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$repo/scripts/lib/libghostty-vt.sh"

mkdir -p "$(dirname "$1")"
output="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
build=(CGO_ENABLED=1)
case "${3:-}" in
  "") ;;
  x86_64-unknown-linux-gnu) build+=(GOOS=linux GOARCH=amd64 "CC=$(vt_zig) cc -target x86_64-linux-gnu.2.28") ;;
  aarch64-unknown-linux-gnu) build+=(GOOS=linux GOARCH=arm64 "CC=$(vt_zig) cc -target aarch64-linux-gnu.2.28") ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
cd "$repo"
env -u CGO_CFLAGS -u CGO_LDFLAGS "${build[@]}" go build -trimpath -buildvcs=false -ldflags='-s -w' -o "$output.unfinished" ./cmd/attn-notebook-sync
# Cargo builds attnd again when this file's time changes, and go build renews the time of a program that it leaves as it is.
if cmp -s "$output.unfinished" "$output"; then rm "$output.unfinished"; else mv -f "$output.unfinished" "$output"; fi
