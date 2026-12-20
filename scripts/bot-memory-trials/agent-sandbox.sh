#!/usr/bin/env bash
# The bot's chat agent, as attn launches it (ATTN_CLAUDE_CHAT_EXECUTABLE). It runs the real agent in a sandbox that sees none of /tmp, /home, /var/tmp or /run/user except the bot's own folder, the sockets, node and the agent's files; no network but the API proxy; user accounts in which its own uid is "user"; and a Claude Code config folder of its own for this chat, so no chat reads another's transcript.
# A variant C bot (.bot/memory-dir names its OptMem memory) also gets MEMORY_DIR, $BOTMEM_RUN/optmem read-only, and, in a dated chat, Python's date.today() set to the chat's date (pydate/sitecustomize.py).
# Needs BOTMEM_RUN, BOTMEM_REAL_AGENT, BOTMEM_NODE_DIR (the node install holding bin/node) and BOTMEM_TOOL_HOME. Keeps what attn sends (agent-stdin.<pid>.jsonl) and the chat's Claude Code folder (claude-config.<pid>) beside the bot's folder.
set -euo pipefail
bot=$PWD
trial=$(dirname "$bot")
sock=$BOTMEM_RUN/sock
home=$BOTMEM_TOOL_HOME
log="$trial/agent-stdin.$$.jsonl"
config="$trial/claude-config.$$"
mkdir -p "$config"
cp "$home/.claude/settings.json" "$config/settings.json"
uid=$(id -u) gid=$(id -g)
printf 'root:x:0:0:root:/root:/bin/bash\nuser:x:%s:%s:user:%s:/bin/bash\nnobody:x:65534:65534:nobody:/:/sbin/nologin\n' "$uid" "$gid" "$home/home" > "$config.passwd"
printf 'root:x:0:\nuser:x:%s:\nnobody:x:65534:\n' "$gid" > "$config.group"
port=18080
here=$(cd "$(dirname "$0")" && pwd)
optmem=()
if [ -f "$bot/.bot/memory-dir" ]; then
  optmem+=(--setenv MEMORY_DIR "$(cat "$bot/.bot/memory-dir")" --ro-bind "$BOTMEM_RUN/optmem" "$BOTMEM_RUN/optmem")
  if [ -s "$trial/clock" ]; then
    day=$(head -c 10 "$trial/clock" | tr / -)
    optmem+=(--setenv BOTMEM_DATE "$day" --setenv PYTHONPATH /tmp/botmem-pydate --ro-bind "$here/pydate" /tmp/botmem-pydate)
  fi
fi
tee -a "$log" | exec bwrap --dev-bind / / --tmpfs /tmp --tmpfs /home --tmpfs /var/tmp --tmpfs /run/user \
  --ro-bind "$BOTMEM_NODE_DIR" /tmp/node --ro-bind "$home/acp" "$home/acp" --ro-bind "$home/bin" "$home/bin" \
  --bind "$config" "$home/.claude" --dir "$home/home" --ro-bind "$config.passwd" /etc/passwd --ro-bind "$config.group" /etc/group --bind "$bot" "$bot" --bind "$sock" "$sock" \
  --unshare-net --unshare-pid --unshare-uts --hostname bot --die-with-parent --chdir "$bot" \
  --clearenv --setenv HOME "$home/home" --setenv USER user --setenv LOGNAME user --setenv SHELL /bin/bash --setenv LANG C.UTF-8 \
  --setenv ATTN_TERMINAL_ID "${ATTN_TERMINAL_ID:-}" \
  --setenv PATH "/tmp/node/bin:/usr/local/bin:/usr/bin:/bin" \
  --setenv ANTHROPIC_BASE_URL "http://127.0.0.1:$port" --setenv BOTMEM_SOCKET "$sock/remember.sock" \
  --setenv CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC 1 "${optmem[@]}" \
  bash -c 'socat TCP-LISTEN:'$port',bind=127.0.0.1,fork,reuseaddr UNIX-CONNECT:'"$sock"'/api.sock & exec "$@"' agent "$BOTMEM_REAL_AGENT" "$@"
