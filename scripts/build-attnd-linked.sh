#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
platform="${1:-$(go env GOOS)_$(go env GOARCH)}"
cross="${2:-}"
[[ -z "$cross" || "$cross" == --cross ]] || { echo "usage: build-attnd-linked.sh [PLATFORM [--cross]]" >&2; exit 2; }
case "$platform" in
  darwin_arm64) triple=aarch64-apple-darwin ;;
  linux_amd64) triple=x86_64-unknown-linux-gnu ;;
  linux_arm64) triple=aarch64-unknown-linux-gnu ;;
  *) echo "error: attnd links its Rust library on darwin_arm64, linux_amd64 and linux_arm64, not $platform" >&2; exit 1 ;;
esac
target=()
[[ -z "$cross" && "$platform" == "$(go env GOHOSTOS)_$(go env GOHOSTARCH)" ]] || target=(--target "$triple")

bash "$root/scripts/lib/rust-build-store.sh" ensure-toolchain attnd-linked
archive="$(env -u CC -u CXX bash "$root/scripts/lib/rust-build-store.sh" provide attnd-linked ${target[@]+"${target[@]}"})"

generated="$root/internal/linked/native_paths_generated_$platform.go"
quoted="${archive//\\/\\\\}"
quoted="${quoted//\"/\\\"}"
pending="$(mktemp "$generated.XXXXXX")"
printf 'package linked\n\n/*\n#cgo LDFLAGS: "%s"\n*/\nimport "C"\n' "$quoted" >"$pending"
if cmp -s "$pending" "$generated"; then
  rm "$pending"
else
  mv "$pending" "$generated"
fi
