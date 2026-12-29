#!/usr/bin/env bash
set -euo pipefail

args=()
skip=0
for arg in "$@"; do
  if [ "$skip" = 1 ]; then
    skip=0
    continue
  fi
  case "$arg" in
    -isysroot | -arch) skip=1 ;;
    --target=* | -mmacosx-version-min=* | -mmacos-version-min=*) ;;
    *) args+=("$arg") ;;
  esac
done
if [ "${#args[@]}" = 1 ] && [ "${args[0]}" = --version ]; then
  scratch="$(mktemp -d "${TMPDIR:-/tmp}/attn-zig-probe.XXXXXX")"
  trap 'rm -rf "$scratch"' EXIT
  cd "$scratch"
  "${ZIG:?ZIG is required}" c++ -target aarch64-macos.11.0 "${args[@]}"
  exit $?
fi
exec "${ZIG:?ZIG is required}" c++ -target aarch64-macos.11.0 \
  -U_LIBCPP_HAS_VENDOR_AVAILABILITY_ANNOTATIONS \
  -D_LIBCPP_HAS_VENDOR_AVAILABILITY_ANNOTATIONS=1 \
  "${args[@]}"
