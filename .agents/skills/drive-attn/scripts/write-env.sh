#!/usr/bin/env bash
set -euo pipefail

tool_home=$1 display=$2 avd=$3 recipe=$4
read -r name < "$tool_home/instance"
if [[ -p $tool_home/owner ]]; then
  echo "$$" >&3
  exec 3>&-
fi
root=$PWD
env_file=/tmp/drive-attn-$name.env
selection=$(./attn instance-env "$name")
eval "$selection"
resources=$(./attn instance resolve --json)
[[ $(jq -r .instance <<< "$resources") = "$name" ]]
paths=$(jq -r '.dataDir, .appPath, .appLocalDataDir, .desktopEntry // empty' <<< "$resources")
while IFS= read -r path; do
  if [[ -e $path || -L $path ]]; then echo "drive-attn: $path already exists" >&2; exit 1; fi
done <<< "$env_file
$HOME/attn-notebook-$name
$paths"
mock_github_port=$(jq -r .mockGitHubPort <<< "$resources")
for tool in wsctl featuremap; do
  ./scripts/blood build "$tool.main" --release -o "$tool_home/$tool" >&2
done
mock_agent=$root/app/scripts/real-app-harness/mockAgent.mjs
mock_acp_codex_agent=$root/app/scripts/real-app-harness/mockAcpCodexAgent.mjs
mock_claude_chat=$root/app/scripts/real-app-harness/mockClaudeChat.mjs
app_manifest=$(jq -r .appLocalDataDir <<< "$resources")/debug/ui-automation.json
pty_host=$root/dist/pty-host/attn-pty-host
pty_host_export=
[ -x "$pty_host" ] && pty_host_export="export ATTN_PTY_HOST_BINARY='$pty_host'"

cat > "$tool_home/base" <<EOF
$selection
cd '$root'
unset ATTN_HARNESS_INSTANCE ATTN_ANALYTICS_INGEST_URL ATTN_INSIDE_APP ATTN_TERMINAL_ID ATTN_SESSION_ID ATTN_AGENT ATTN_WRAPPER_PATH ATTN_CODEX_SHARED_PROFILE CODEX_THREAD_ID ATTN_OPENCODE_PROFILE OPENCODE_SESSION_ID
export ATTN_CLAUDE_EXECUTABLE='$mock_agent' ATTN_CODEX_EXECUTABLE='$mock_agent' ATTN_OPENCODE_EXECUTABLE='$tool_home/absent/opencode' ATTN_CLAUDE_CHAT_EXECUTABLE='$mock_claude_chat' ATTN_CODEX_CHAT_EXECUTABLE='$mock_acp_codex_agent' ATTN_HEADLESS_TASKS=off ATTN_TEST_KEYCHAIN=none
export ATTN_TOOL_HOME=$tool_home ATTN_SCRATCH_TOOL_HOME=1
export ATTN_AGY_CHAT_EXECUTABLE='$tool_home/absent/agy' ATTN_OPENCODE_CHAT_EXECUTABLE='$tool_home/absent/opencode' ATTN_PI_CHAT_EXECUTABLE='$tool_home/absent/pi-acp' ATTN_ATTNX_CHAT_EXECUTABLE='$tool_home/absent/attnx'
$pty_host_export
export ATTN_MOCK_GH_TOKEN=test-token ATTN_MOCK_GH_HOST=mock.github.local
DRIVE_ENV=$env_file
wsctl() { '$tool_home/wsctl' "\$@"; }
drive() { '$tool_home/featuremap' drive "\$@"; }
bridge() {
  case "\${1:--}" in
    -*) node app/scripts/real-app-harness/ui-automation-cli.mjs "\$@" ;;
    *) '$tool_home/featuremap' app '$app_manifest' "\$@" ;;
  esac
}
[ "\$ATTN_INSTANCE" = $name ] || { echo "drive-attn: $env_file does not select instance $name" >&2; return 1; }
EOF
if [[ -n $display ]]; then
  authority=$tool_home/Xauthority
  cookie=$(mcookie)
  touch "$authority"
  xauth -f "$authority" add :0 . "$cookie"
  number=$((100 + RANDOM % 900))
  while [[ -e /tmp/.X11-unix/X$number ]]; do number=$((number + 1)); done
  read -r number < <(exec Xvfb ":$number" -displayfd 1 -auth "$authority" -nolisten tcp -noreset -screen 0 2560x1440x24)
  xauth -f "$authority" add ":$number" . "$cookie"
  echo 'unset WAYLAND_DISPLAY XDG_SESSION_TYPE HYPRLAND_INSTANCE_SIGNATURE' >> "$tool_home/base"
  printf 'export DISPLAY=:%s XAUTHORITY=%q\n' "$number" "$authority" >> "$tool_home/base"
fi
serial=${ANDROID_SERIAL:-${HANDSET:-}}
if [[ -n $avd ]]; then
  sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
  export ADB_SERVER_SOCKET=localfilesystem:$tool_home/adb
  socat -u "UNIX-LISTEN:$tool_home/console" STDOUT > "$tool_home/port" &
  listener=$!
  mkfifo "$tool_home/log"
  TMPDIR=$tool_home XDG_RUNTIME_DIR=$tool_home "$sdk/emulator/emulator" -avd "$avd" \
    -read-only -no-window -no-audio -no-boot-anim -no-snapshot \
    -report-console "unix:$tool_home/console" > "$tool_home/log" 2>&1 &
  emulator=$!
  echo "$emulator" > "$tool_home/emulator"
  if ! grep -q 'Boot completed' < <(tee -p "$tool_home/emulator.log" < "$tool_home/log"); then
    cat "$tool_home/emulator.log" >&2
    exit 1
  fi
  wait "$listener"
  serial=emulator-$(cat "$tool_home/port")
  printf 'export ANDROID_HOME=%q\n' "$sdk" >> "$tool_home/base"
  printf 'export PATH=%q:$PATH\n' "$sdk/platform-tools" >> "$tool_home/base"
  "$sdk/platform-tools/adb" -s "$serial" wait-for-device &
  wait -n -p first "$!" "$emulator"
  [[ $first != "$emulator" ]]
fi
if [[ -n $serial ]]; then
  if [[ -n ${ADB_SERVER_SOCKET:-} ]]; then printf 'export ADB_SERVER_SOCKET=%q\n' "$ADB_SERVER_SOCKET" >> "$tool_home/base"; fi
  printf 'export ANDROID_SERIAL=%q HANDSET=%q\n' "$serial" "$serial" >> "$tool_home/base"
fi
read -r server < <(exec node scripts/mock-github.mjs --port "$mock_github_port" --fixture app/scripts/real-app-harness/fixtures/github-snapshot.json)
printf 'export ATTN_MOCK_GH_URL=%q\n' "$(jq -r .url <<< "$server")" >> "$tool_home/base"
chmod 600 "$tool_home/base"
cp "$tool_home/base" "$tool_home/env"
ln "$tool_home/env" "$env_file"
exec bash -ec '. "$1"; shift; '"$recipe" bash "$env_file"
