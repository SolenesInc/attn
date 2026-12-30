#!/bin/bash
# Defines chromium_engine_framework PLATFORM, which prints the path of the Chromium engine framework
# internal/chromium/engine.lock pins for PLATFORM (goos_goarch), fetched once into the build cache.

source "$(dirname "${BASH_SOURCE[0]}")/sha256.sh"
source "$(dirname "${BASH_SOURCE[0]}")/build-ui.sh"

chromium_engine_lock="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/internal/chromium/engine.lock"

chromium_engine_field() {
  sed -n "s/^$1=//p" "$chromium_engine_lock"
}

chromium_engine_framework() (
  set -eo pipefail
  platform="$1"
  url="$(chromium_engine_field "url_${platform}")"
  digest="$(chromium_engine_field "sha256_${platform}")"
  inside="$(chromium_engine_field "framework_${platform}")"
  if [ -z "$url" ] || [ -z "$digest" ] || [ -z "$inside" ]; then
    echo "error: ${chromium_engine_lock} pins no Chromium engine for ${platform}" >&2
    exit 1
  fi
  cache="${XDG_CACHE_HOME:-$HOME/Library/Caches}/attn/chromium/${digest}"
  if [ ! -d "${cache}/Chromium Embedded Framework.framework" ]; then
    mkdir -p "${cache%/*}"
    scratch="$(mktemp -d "${cache%/*}/.fetch.XXXXXX")"
    trap 'rm -rf "$scratch"' EXIT
    UI_FD=2 ui_row "chromium-engine" active "downloading" "${url##*/}"
    curl -fL --retry 3 --silent --show-error -o "${scratch}/engine.tar.bz2" "$url"
    got="$(sha256 "${scratch}/engine.tar.bz2" | cut -d' ' -f1)"
    if [ "$got" != "$digest" ]; then
      echo "error: the Chromium engine from ${url} has sha256 ${got}, not engine.lock's ${digest}" >&2
      exit 1
    fi
    tar -xjf "${scratch}/engine.tar.bz2" -C "$scratch" "$inside"
    mkdir -p "${scratch}/engine"
    mv "${scratch}/${inside}" "${scratch}/engine/Chromium Embedded Framework.framework"
    rm -rf "$cache"
    mv "${scratch}/engine" "$cache"
  fi
  printf '%s' "${cache}/Chromium Embedded Framework.framework"
)
