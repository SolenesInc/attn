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
exec "${ZIG:?ZIG is required}" c++ -target aarch64-macos.11.0 "${args[@]}"
