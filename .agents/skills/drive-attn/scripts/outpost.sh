#!/usr/bin/env bash
set -euo pipefail

usage="usage: outpost.sh [--sign-in <claude|agy>]... <name> <ssh-destination>"
providers=()
while [ "${1:-}" = --sign-in ]; do
  providers+=("${2:?$usage}")
  shift 2
done
name=${1:?$usage}
destination=${2:?$usage}
mock=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)/app/scripts/real-app-harness
remote_attn="~/.local/share/attn-outpost-instances/$name/attn"
tool_home=$(ssh -o BatchMode=yes "$destination" "ATTN_INSTANCE=$name $remote_attn instance resolve --field dataDir")/tool-home
claude=$tool_home/bin/mock-agent
if [ ${#providers[@]} -gt 0 ]; then
  [ -n "${ATTN_TEST_ACCOUNTS:-}" ] || { echo "drive-attn: --sign-in needs ATTN_TEST_ACCOUNTS, the command that signs a tool home in to your test accounts, set to its name on $destination. drive-attn never copies your own sign-in." >&2; exit 1; }
  ssh -o BatchMode=yes "$destination" "ATTN_TEST_ACCOUNTS=$(printf %q "$ATTN_TEST_ACCOUNTS") bash -s -- $tool_home ${providers[*]}" < "$(dirname "$0")/sign-in.sh"
  [[ " ${providers[*]} " != *" claude "* ]] || claude=$tool_home/bin/claude
fi

ssh -o BatchMode=yes "$destination" "mkdir -p $tool_home/bin && cat > $tool_home/bin/mockAgent.mjs" < "$mock/mockAgent.mjs"
for module in mockClaudeChat.mjs mockCodexShared.mjs goValues.generated.mjs; do
  ssh -o BatchMode=yes "$destination" "cat > $tool_home/bin/$module" < "$mock/$module"
done
ssh -o BatchMode=yes "$destination" bash -s -- "$name" "$remote_attn" "$tool_home" "$claude" <<'EOF'
set -euo pipefail
export ATTN_INSTANCE=$1
attn=${2/#\~/$HOME} tool_home=$3 claude=$4
pid=$(cat "$($attn instance resolve --field dataDir)/attn.pid")
if ! tr '\0' '\n' < /proc/$pid/environ | grep -qx ATTN_SCRATCH_TOOL_HOME=1; then
  echo "drive-attn: the $1 daemon on $(hostname) (pid $pid) runs without ATTN_SCRATCH_TOOL_HOME=1, so its harnesses use your real homes there. Add the outpost from the instance shell, whose daemon passes it on." >&2
  exit 1
fi
cat > "$tool_home/bin/mock-agent" <<WRAPPER
#!/bin/sh
export ATTN_TOOL_HOME=$tool_home
exec $(command -v node) $tool_home/bin/mockAgent.mjs "\$@"
WRAPPER
chmod +x "$tool_home/bin/mock-agent"
$attn settings set claude_terminal_executable "$claude" > /dev/null
$attn settings set codex_terminal_executable "$tool_home/bin/mock-agent" > /dev/null
EOF
echo "$tool_home"
