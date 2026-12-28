#!/usr/bin/env bash
set -euo pipefail

name=${1:?usage: write-env.sh <name>}
root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
env_file=/tmp/drive-attn-$name.env
cd "$root"

selection=$(./attn instance-env "$name")
eval "$selection"
mock_github_port=$(./attn instance resolve --field mockGitHubPort)
tool_home=$(mktemp -d /tmp/drive-attn-toolhome.XXXX)
for tool in wsctl featuremap; do
  ./scripts/blood build "$tool.main" --release -o "$tool_home/$tool" >&2
done
mock_agent=$root/app/scripts/real-app-harness/mockAgent.mjs
mock_acp_codex_agent=$root/app/scripts/real-app-harness/mockAcpCodexAgent.mjs
mock_claude_chat=$root/app/scripts/real-app-harness/mockClaudeChat.mjs
app_manifest=$(node --input-type=module -e "import { manifestPathForInstance } from '$root/app/scripts/real-app-harness/harnessInstance.mjs'; console.log(manifestPathForInstance('$name'));")
pty_host=$root/dist/pty-host/attn-pty-host
pty_host_export=
[ -x "$pty_host" ] && pty_host_export="export ATTN_PTY_HOST_BINARY='$pty_host'"

cat > "$env_file" <<EOF
$selection
cd '$root'
unset ATTN_ANALYTICS_INGEST_URL ATTN_INSIDE_APP ATTN_TERMINAL_ID ATTN_SESSION_ID ATTN_AGENT ATTN_WRAPPER_PATH ATTN_CODEX_SHARED_PROFILE CODEX_THREAD_ID ATTN_OPENCODE_PROFILE OPENCODE_SESSION_ID
export ATTN_CLAUDE_EXECUTABLE='$mock_agent' ATTN_CODEX_EXECUTABLE='$mock_agent' ATTN_OPENCODE_EXECUTABLE='$tool_home/absent/opencode' ATTN_CLAUDE_CHAT_EXECUTABLE='$mock_claude_chat' ATTN_CODEX_CHAT_EXECUTABLE='$mock_acp_codex_agent' ATTN_HEADLESS_TASKS=off ATTN_TEST_KEYCHAIN=none
export ATTN_TOOL_HOME=$tool_home ATTN_SCRATCH_TOOL_HOME=1
export ATTN_AGY_CHAT_EXECUTABLE='$tool_home/absent/agy' ATTN_OPENCODE_CHAT_EXECUTABLE='$tool_home/absent/opencode' ATTN_PI_CHAT_EXECUTABLE='$tool_home/absent/pi-acp' ATTN_ATTNX_CHAT_EXECUTABLE='$tool_home/absent/attnx'
$pty_host_export
export ATTN_MOCK_GH_URL=http://127.0.0.1:$mock_github_port ATTN_MOCK_GH_TOKEN=test-token ATTN_MOCK_GH_HOST=mock.github.local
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
if [ -S "$HOME/.attn-$name/attn.sock" ] && [ "$ATTN_INSTANCE" = "$name" ]; then
  echo "write-env: stopping the daemon of $name, which runs without this environment and so can start real agents" >&2
  ./attn daemon stop >&2
fi
echo "$env_file"
