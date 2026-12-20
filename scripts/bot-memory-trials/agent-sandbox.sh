#!/usr/bin/env bash
# The bot's chat agent, as attn launches it (ATTN_CLAUDE_CHAT_EXECUTABLE). It runs the real agent in a sandbox that sees, of $BOTMEM_RUN, only the bot's own folder and the sockets: no network but the API proxy, no other trial's files, no fact store.
# Needs BOTMEM_RUN, BOTMEM_REAL_AGENT, BOTMEM_NODE_BIN and BOTMEM_HOME; logs what attn sends to agent-stdin.<pid>.jsonl beside the bot's folder.
set -euo pipefail
bot=$PWD
sock=$BOTMEM_RUN/sock
log="$(dirname "$bot")/agent-stdin.$$.jsonl"
port=18080
tee -a "$log" | exec bwrap --dev-bind / / --tmpfs "$BOTMEM_RUN" --bind "$bot" "$bot" --bind "$sock" "$sock" \
  --unshare-net --unshare-pid --die-with-parent --chdir "$bot" \
  --setenv HOME "$BOTMEM_HOME" --setenv USER user --setenv LOGNAME user \
  --setenv PATH "$BOTMEM_NODE_BIN:/usr/local/bin:/usr/bin:/bin" \
  --setenv ANTHROPIC_BASE_URL "http://127.0.0.1:$port" --setenv BOTMEM_SOCKET "$sock/remember.sock" \
  --setenv CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC 1 \
  --unsetenv BOTMEM_RUN --unsetenv BOTMEM_REAL_AGENT --unsetenv BOTMEM_HOME --unsetenv BOTMEM_NODE_BIN \
  bash -c 'socat TCP-LISTEN:'$port',bind=127.0.0.1,fork,reuseaddr UNIX-CONNECT:'"$sock"'/api.sock & exec "$@"' agent "$BOTMEM_REAL_AGENT" "$@"
