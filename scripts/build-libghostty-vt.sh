#!/bin/bash
set -euo pipefail

source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/libghostty-vt.sh"
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/build-ui.sh"
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/release-asset.sh"

platform="$(vt_default_platform)"
output_dir="$(vt_output_dir_for "$platform")"
key="$(vt_key)"

build_from_source() {
  if [[ "${ATTN_VT_FROM_SOURCE:-}" != 1 && -L "$output_dir" && -f "$output_dir/lib/libghostty-vt.a" && -f "$output_dir.source-key" ]] &&
    [[ "$(cat "$output_dir.source-key")" == "$(vt_source_key "$platform")" ]]; then
    vt_use_artifact "$platform" "$(cd "$output_dir" && pwd -P)"
    return
  fi
  vt_build_from_source "$platform"
  ui_row "libghostty-vt" ok "built from source" "$output_dir"
  if _ui_is_verbose; then
    sha256 "$(vt_lib_for "$platform")"
  fi
}

if [[ "${ATTN_VT_FROM_SOURCE:-}" == "1" ]]; then
  ui_row "libghostty-vt" active "building from source" "($platform, ATTN_VT_FROM_SOURCE=1)"
  build_from_source
  exit 0
fi

lock_key="$(vt_lock_field key)"
lock_sha="$(vt_lock_field "sha256_${platform}")"

if [[ -z "$lock_key" || "$key" != "$lock_key" ]]; then
  ui_row "libghostty-vt" warn "no prebuilt for key ${key:0:12}" "building $platform from source"
  build_from_source
  exit 0
fi

if [[ -z "$lock_sha" ]]; then
  ui_row "libghostty-vt" warn "no prebuilt for $platform" "building from source"
  build_from_source
  exit 0
fi

cache_parent="$(vt_cache_root)/$platform"
mkdir -p "$cache_parent"
cache_parent="$(cd "$cache_parent" && pwd -P)"
cached="$cache_parent/$lock_sha"
if [[ -f "$cached/lib/libghostty-vt.a" ]]; then
  vt_use_artifact "$platform" "$cached"
  exit 0
fi

asset="$(vt_asset_name_for "$platform")"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/attn-vt-dl.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT

ui_row "libghostty-vt" active "downloading prebuilt" "($platform, ${key:0:12})"
if ! release_asset_download "$VT_REPO" "$VT_RELEASE_TAG" "$asset" "$tmp/$asset"; then
  UI_FD=2 ui_row "libghostty-vt" warn "download failed" "falling back to source build"
  build_from_source
  exit 0
fi

if ! echo "${lock_sha}  $tmp/$asset" | sha256 -c - >/dev/null 2>&1; then
  UI_FD=2 ui_row "libghostty-vt" warn "sha256 mismatch for $asset" "expected $lock_sha; falling back to source build"
  build_from_source
  exit 0
fi

tar -xzf "$tmp/$asset" -C "$tmp"
cached="$(vt_cache_artifact "$platform" "$lock_sha" "$tmp/ghostty-vt/$platform")"
vt_use_artifact "$platform" "$cached"
ui_row "libghostty-vt" ok "prebuilt" "$cached"
if _ui_is_verbose; then
  sha256 "$(vt_lib_for "$platform")"
fi
