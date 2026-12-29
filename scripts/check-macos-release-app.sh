#!/usr/bin/env bash
#
# Check that a built attn.app carries what users' installs depend on, whichever
# app shell built it: the bundle id and URL scheme attn resolves for the
# instance, so grants and links carry over; the version; the bundled binaries,
# none of them the main executable named attn; the Chromium engine and its five
# helpers; the hardened runtime on each, and the app's team and a timestamp on
# each when a team signed it, which notarization and library validation require;
# the renderer's JIT entitlement, and no disable-library-validation in a
# team-signed app; the microphone, camera and Bluetooth entitlements and their
# usage texts, without which macOS ends the app when a page reaches for one; and
# a valid signature.
#
# usage: scripts/check-macos-release-app.sh APP VERSION
#
# INSTANCE names the instance the app was built for; empty is the default.
set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 APP VERSION" >&2
  exit 2
fi
app="${1%/}"
version="$2"
instance="${INSTANCE:-}"
macos="$app/Contents/MacOS"
failures=0

fail() {
  echo "release app check: $*" >&2
  failures=$((failures + 1))
}

plist() {
  /usr/libexec/PlistBuddy -c "Print :$1" "$app/Contents/Info.plist" 2>/dev/null || true
}

expect() {
  local what="$1" got="$2" want="$3"
  if [[ "$got" != "$want" ]]; then
    fail "$what is '$got', want '$want'"
  fi
}

want_id="$("$macos/attn" instance resolve --instance "$instance" --field bundleId)"
want_scheme="$("$macos/attn" instance resolve --instance "$instance" --field deepLinkScheme)"
expect CFBundleIdentifier "$(plist CFBundleIdentifier)" "$want_id"
expect "the URL scheme" "$(plist CFBundleURLTypes:0:CFBundleURLSchemes:0)" "$want_scheme"
expect CFBundleShortVersionString "$(plist CFBundleShortVersionString)" "$version"
expect "attnd --version" "$("$macos/attnd" --version)" "$version"
for usage in NSBluetoothAlwaysUsageDescription NSCameraUsageDescription NSMicrophoneUsageDescription; do
  if [[ -z "$(plist "$usage")" ]]; then
    fail "Info.plist has no $usage"
  fi
done

entitlements="$(mktemp)"
trap 'rm -f "$entitlements"' EXIT
entitled() {
  codesign -d --entitlements - --xml "$1" >"$entitlements" 2>/dev/null || true
  [[ "$(/usr/libexec/PlistBuddy -c "Print :$2" "$entitlements" 2>/dev/null)" == true ]]
}

signature_field() {
  { codesign -dvv "$1" 2>&1 || true; } | sed -n "s/^$2=//p"
}

team="$(signature_field "$app" TeamIdentifier)"
signed_by_team=false
[[ -n "$team" && "$team" != "not set" ]] && signed_by_team=true

check_signed() {
  local code="$1" name="${1#"$app"/}" signature flags code_team timestamp
  signature="$(codesign -dvv "$code" 2>&1 || true)"
  flags="${signature#*flags=*(}"
  flags="${flags%%)*}"
  if [[ ",$flags," != *,runtime,* ]]; then
    fail "$name is not signed with the hardened runtime"
  fi
  code_team="$(signature_field "$code" TeamIdentifier)"
  if [[ "$code_team" != "$team" ]]; then
    fail "$name is signed by team '$code_team', the app by '$team'"
  fi
  timestamp="$(signature_field "$code" Timestamp)"
  if [[ "$signed_by_team" == true && -z "$timestamp" ]]; then
    fail "$name has no secure timestamp"
  fi
  if ! codesign --verify --strict -v "$code"; then
    fail "$name's signature does not verify"
  fi
  echo "release app check: $name: team $code_team, flags $flags, timestamp ${timestamp:-none}"
}

executable="$(plist CFBundleExecutable)"
if [[ "$executable" == attn ]]; then
  fail "the main executable is named attn, which is the CLI's name"
fi
for binary in "$executable" attnd attn attn-pty-host attn-module-check; do
  if [[ ! -x "$macos/$binary" ]]; then
    fail "$macos/$binary is missing or not executable"
    continue
  fi
  check_signed "$macos/$binary"
done

frameworks="$app/Contents/Frameworks"
engine="$frameworks/Chromium Embedded Framework.framework"
if [[ -d "$engine" ]]; then
  for code in "$engine" "$engine/Libraries/"*.dylib; do
    check_signed "$code"
  done
else
  fail "the app carries no Chromium engine at $engine"
fi
for kind in "" " (GPU)" " (Renderer)" " (Plugin)" " (Alerts)"; do
  helper="$frameworks/attn-app Helper${kind}.app"
  if [[ ! -x "$helper/Contents/MacOS/attn-app Helper${kind}" ]]; then
    fail "$helper is missing or not executable"
    continue
  fi
  check_signed "$helper"
  if [[ "$kind" == " (Renderer)" ]] && ! entitled "$helper" com.apple.security.cs.allow-jit; then
    fail "the renderer helper lacks com.apple.security.cs.allow-jit"
  fi
  if [[ "$signed_by_team" == true ]] && entitled "$helper" com.apple.security.cs.disable-library-validation; then
    fail "attn-app Helper${kind} turns library validation off in a team-signed app"
  fi
done

if [[ "$signed_by_team" == true ]] && entitled "$app" com.apple.security.cs.disable-library-validation; then
  fail "the app turns library validation off in a team-signed app"
fi
for device in audio-input bluetooth camera; do
  if ! entitled "$app" "com.apple.security.device.$device"; then
    fail "the app lacks the com.apple.security.device.$device entitlement"
  fi
done
if ! codesign --verify --deep --strict "$app"; then
  fail "the signature does not verify"
fi

if [[ "$failures" -gt 0 ]]; then
  exit 1
fi
echo "release app check: $app is $want_id $version, scheme $want_scheme, executable $executable"
