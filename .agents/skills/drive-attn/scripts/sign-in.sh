#!/usr/bin/env bash
set -euo pipefail

usage="usage: sign-in.sh <tool home> <claude|agy>..."
home=${1:?$usage}
shift
[ $# -gt 0 ] || { echo "$usage" >&2; exit 2; }
if [ -z "${ATTN_TEST_ACCOUNTS:-}" ]; then
  echo "drive-attn: this recipe needs ATTN_TEST_ACCOUNTS, the command that signs a tool home in to your test accounts, on $(hostname). Set it in your environment and run again. drive-attn never copies your own sign-in." >&2
  exit 1
fi

mkdir -p "$home/bin"
for provider in "$@"; do
  "$ATTN_TEST_ACCOUNTS" install "$provider" "$home"
  case $provider in
    claude)
      command -v jq > /dev/null || { echo "drive-attn: jq is not on PATH on $(hostname)" >&2; exit 1; }
      claude=$(command -v claude) || { echo "drive-attn: claude is not on PATH on $(hostname)" >&2; exit 1; }
      cat > "$home/bin/claude" <<WRAPPER
#!/bin/sh
export CLAUDE_CONFIG_DIR=$home/.claude ANTHROPIC_CONFIG_DIR=$home/.config/anthropic
token=\$(jq -r '.env.CLAUDE_CODE_OAUTH_TOKEN // empty' $home/.claude/settings.json 2>/dev/null)
[ -z "\$token" ] || export CLAUDE_CODE_OAUTH_TOKEN="\$token"
exec $claude "\$@"
WRAPPER
      chmod +x "$home/bin/claude"
      ;;
  esac
done
