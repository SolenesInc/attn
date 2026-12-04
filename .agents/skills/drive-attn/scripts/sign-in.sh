#!/usr/bin/env bash
set -euo pipefail

usage="usage: sign-in.sh <tool home> <claude|openai|agy>..."
home=${1:?$usage}
shift
[ $# -gt 0 ] || { echo "$usage" >&2; exit 2; }
if [ -z "${ATTN_TEST_ACCOUNTS:-}" ]; then
  echo "drive-attn: this recipe needs ATTN_TEST_ACCOUNTS, the command that signs a tool home in to your test accounts, on $(hostname). Set it in your environment and run again. drive-attn never copies your own sign-in." >&2
  exit 1
fi

agy_no_bus=unix:path=/nonexistent/test-accounts-no-bus
mkdir -p "$home/bin"
for provider in "$@"; do
  "$ATTN_TEST_ACCOUNTS" install "$provider" "$home"
  case $provider in
    claude)
      claude=$(command -v claude) || { echo "drive-attn: claude is not on PATH on $(hostname)" >&2; exit 1; }
      printf '#!/bin/sh\nexport CLAUDE_CONFIG_DIR=%s/.claude\nexec %s "$@"\n' "$home" "$claude" > "$home/bin/claude"
      chmod +x "$home/bin/claude"
      [ "$(uname)" != Darwin ] || echo "drive-attn: on macOS, Claude Code also reads your own sign-in from the Keychain, so this Claude Code is not isolated from it." >&2
      ;;
    agy)
      agy=$( { command -v mise > /dev/null && mise which agy; } || command -v agy) || { echo "drive-attn: agy is not on PATH on $(hostname)" >&2; exit 1; }
      config=$home/.sigma/config.toml
      mkdir -p "$home/.sigma"
      grep -qx '\[providers.agy\]' "$config" 2> /dev/null || printf '\n[providers.agy]\ndriver = "agy"\nbinary = "%s"\nenv = { HOME = "%s", DBUS_SESSION_BUS_ADDRESS = "%s", XDG_CONFIG_HOME = "%s/.config" }\n' "$agy" "$home" "$agy_no_bus" "$home" >> "$config"
      ;;
  esac
done
