#!/usr/bin/env bash
set -euo pipefail

started=$SECONDS
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/build-ui.sh"

readonly usage="usage: scripts/build-outpost-binaries.sh linux/amd64|linux/arm64

Builds attn, attnd and attn-pty-host for one outpost platform in this checkout,
with the build identity of ./attnd, and puts them in the outpost build cache of
the instance INSTANCE names (empty: production). make install runs it after
make build, once for each fleet platform other than this machine's, while the
app builds. The binaries stay in dist/outpost/linux_<arch>.

Environment:
  INSTANCE               the instance whose cache receives the build
  INSTANCE_SELECT_UNSET  the env -u flags that drop inherited routing, as the
                         Makefile passes them for a named instance"

case "${1:-}" in
  linux/amd64) arch=amd64 ;;
  linux/arm64) arch=arm64 ;;
  -h | --help) echo "$usage"; exit 0 ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
readonly platform="$1"
[[ $# -eq 1 ]] || { echo "$usage" >&2; exit 2; }

readonly attnd="$PWD/attnd"
[[ -x "$attnd" ]] || { echo "no $attnd; run make build first" >&2; exit 1; }
put=("$attnd")
if [[ -n "${INSTANCE:-}" ]]; then
  # shellcheck disable=SC2206 # the unset flags are a word list by construction
  put=(env ${INSTANCE_SELECT_UNSET:?INSTANCE_SELECT_UNSET must carry the env -u flags} ATTN_INSTANCE="$INSTANCE" "$attnd")
fi

identity="$("$attnd" --build-info-json)"
field() { jq -r ".$1" <<<"$identity"; }
build="$(jq -c '{version, source_fingerprint: .sourceFingerprint, protocol_version: .protocolVersion}' <<<"$identity")"

out="dist/outpost/linux_$arch"
rm -rf "$out"
mkdir -p "$out"
make_flags=()
if ! _ui_is_verbose; then
  make_flags+=(--no-print-directory)
fi
ATTN_BUILD_HEADER_SHOWN=1 make ${make_flags[@]+"${make_flags[@]}"} "build-linux-$arch" OUTPUT="$out/attn" \
  VERSION="$(field version)" SOURCE_FINGERPRINT="$(field sourceFingerprint)" \
  GIT_COMMIT="$(field gitCommit)" BUILD_TIME="$(field buildTime)" CHANNEL="$(field channel)"
cp "dist/pty-host/linux_$arch/attn-pty-host" "$out/attn-pty-host"

for name in attn attnd attn-pty-host; do
  binary="$out/$name"
  size="$(wc -c <"$binary" | tr -d ' ')"
  if command -v sha256sum >/dev/null; then
    digest="$(sha256sum "$binary" | cut -d' ' -f1)"
  else
    digest="$(shasum -a 256 "$binary" | cut -d' ' -f1)"
  fi
  "${put[@]}" _outpost-cache-put --build "$build" --platform "$platform" --name "$name" --size "$size" --sha256 "$digest" <"$binary"
done
elapsed=$((SECONDS - started))
if _ui_is_verbose; then
  ui_row "$platform" ok "cached for outposts" "$(field version) ($(field sourceFingerprint)) · ${elapsed}s"
else
  ui_row "$platform" ok "cached for outposts" "${elapsed}s"
fi
