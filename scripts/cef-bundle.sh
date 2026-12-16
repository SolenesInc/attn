#!/usr/bin/env bash
# Spike: put CEF's framework and the helper apps into an app bundle and sign them.
#   scripts/cef-bundle.sh <app bundle> <helper binary> <codesign identity>
# CEF_DIR: the unpacked CEF distribution (holds "Chromium Embedded Framework.framework").
# HELPER_ENTITLEMENTS: optional entitlements plist for every helper.
# RENDERER_ENTITLEMENTS: optional entitlements plist for the renderer helper only.
set -eo pipefail

app="${1:?app bundle}"
helper_bin="${2:?helper binary}"
identity="${3:?codesign identity}"
cef_dir="${CEF_DIR:?CEF_DIR}"

exe="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$app/Contents/Info.plist")"
bundle_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")"
frameworks="$app/Contents/Frameworks"
mkdir -p "$frameworks"
rm -rf "$frameworks/Chromium Embedded Framework.framework"
cp -cR "$cef_dir/Chromium Embedded Framework.framework" "$frameworks/"

for kind in "" " (GPU)" " (Renderer)" " (Plugin)" " (Alerts)"; do
  name="$exe Helper$kind"
  suffix="$(printf '%s' "$kind" | tr -d ' ()' | tr '[:upper:]' '[:lower:]')"
  contents="$frameworks/$name.app/Contents"
  rm -rf "$frameworks/$name.app"
  mkdir -p "$contents/MacOS"
  cp "$helper_bin" "$contents/MacOS/$name"
  cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>$name</string>
  <key>CFBundleIdentifier</key><string>$bundle_id.helper${suffix:+.$suffix}</string>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSUIElement</key><string>1</string>
  <key>LSEnvironment</key><dict><key>MallocNanoZone</key><string>0</string></dict>
</dict>
</plist>
PLIST
  ents="${HELPER_ENTITLEMENTS:-}"
  if [ "$kind" = " (Renderer)" ] && [ -n "${RENDERER_ENTITLEMENTS:-}" ]; then ents="$RENDERER_ENTITLEMENTS"; fi
  args=(--force --options runtime --sign "$identity")
  [ -n "$ents" ] && args+=(--entitlements "$ents")
  codesign "${args[@]}" "$frameworks/$name.app"
done
codesign --force --sign "$identity" "$frameworks/Chromium Embedded Framework.framework"
echo ">>> CEF bundled into $app"
