#!/usr/bin/env bash
set -euo pipefail

target="${ATTN_RUST_LINK_TARGET:?ATTN_RUST_LINK_TARGET is required}"

args=()
for arg in "$@"; do
  case "$arg" in
    --target=*-unknown-linux-gnu | -Wl,--fix-cortex-a53-843419) ;;
    *) args+=("$arg") ;;
  esac
done
exec "${ZIG:?ZIG is required}" cc -target "$target" "${args[@]}"
