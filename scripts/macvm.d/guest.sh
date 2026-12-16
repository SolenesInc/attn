#!/bin/sh
# Runs inside a macvm guest, piped in by macvm.sh. The Cirrus base image has SIP
# off and passwordless sudo, so permissions are written directly with no clicks.
#
#   guest.sh prepare           approve screen capture by the Tart guest agent
#   guest.sh install-app APP   sign APP ad hoc, register it, grant capture and input
set -eu

# macOS 26 asks before a capture "bypasses the window picker", once per client.
# replayd rewrites ScreenCaptureApprovals.plist from memory, so it must be
# stopped while the file changes or the entry is lost.
approve_capture() {
    launchctl bootout "gui/$(id -u)/com.apple.replayd" 2>/dev/null || true
    /usr/bin/python3 -I - "$@" <<'PY'
import datetime, pathlib, plistlib, sys
path = pathlib.Path.home() / "Library/Group Containers/group.com.apple.replayd/ScreenCaptureApprovals.plist"
approvals = plistlib.loads(path.read_bytes()) if path.exists() else {}
now = datetime.datetime.now(datetime.timezone.utc).replace(tzinfo=None)
for key in sys.argv[1:]:
    approvals[key] = {
        "kScreenCaptureAlertableUsageCount": 1,
        "kScreenCaptureApprovalLastAlerted": now,
        "kScreenCaptureApprovalLastUsed": now,
        "kScreenCapturePrivacyHintDate": now + datetime.timedelta(days=3650),
        "kScreenCapturePrivacyHintPolicy": 315360000,
    }
path.parent.mkdir(parents=True, exist_ok=True)
path.write_bytes(plistlib.dumps(approvals, fmt=plistlib.FMT_BINARY))
PY
    launchctl bootstrap "gui/$(id -u)" /System/Library/LaunchAgents/com.apple.replayd.plist
}

grant() { # bundle_id
    for service in kTCCServiceScreenCapture kTCCServiceAccessibility kTCCServicePostEvent; do
        sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" \
            "INSERT OR REPLACE INTO access (service,client,client_type,auth_value,auth_reason,auth_version,flags) VALUES ('$service','$1',0,2,4,1,0);"
    done
    sudo killall tccd 2>/dev/null || true
    killall tccd 2>/dev/null || true
}

case "${1:-}" in
prepare)
    # The first swiftc in a fresh guest builds the SDK module cache: 298 s for a
    # four-line CoreGraphics tool with the host at load average 100, then 4 s.
    # Clones inherit the cache.
    warm="$(mktemp -d)/warm.swift"
    printf 'import AppKit\nimport AVFoundation\nimport CoreGraphics\nimport ScreenCaptureKit\n' >"$warm"
    swiftc "$warm" -o "${warm%.swift}"
    # The image restores a Terminal window at login; quitting it here keeps it
    # out of every clone's screen.
    osascript -e 'tell application "Terminal" to quit'
    # replayd's group container must exist before the approval is written, or
    # containermanagerd recreates it empty on the clone's first boot. A first
    # capture makes replayd create it.
    screencapture -x "$(mktemp -d)/first.png" || true
    container="$HOME/Library/Group Containers/group.com.apple.replayd"
    [ -f "$container/.com.apple.containermanagerd.metadata.plist" ] ||
        { echo "guest: replayd did not create $container" >&2; exit 1; }
    approve_capture "$(/usr/bin/python3 -I -c 'import os; print(os.path.realpath("/opt/homebrew/bin/tart-guest-agent"))')"
    ;;
install-app)
    app="$2"
    [ -d "$app" ] || { echo "guest: no app at $app" >&2; exit 1; }
    codesign --force --deep --sign - "$app"
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"
    bundle_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")"
    grant "$bundle_id"
    approve_capture "file://$(/usr/bin/python3 -I -c 'import sys, urllib.parse; print(urllib.parse.quote(sys.argv[1]))' "$app")/"
    echo "installed $app ($bundle_id), signed ad hoc, granted Screen Recording, Accessibility and input"
    ;;
*)
    echo "guest.sh: unknown command ${1:-}" >&2
    exit 2
    ;;
esac
