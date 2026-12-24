#!/usr/bin/env bash
# Starts a Linux build of the Rust attnd on Debian 10, whose glibc is 2.28,
# the oldest that attn supports, and checks that it refuses a real attn folder
# there.
set -euo pipefail

readonly usage="usage: rust-attnd-on-glibc-2.28.sh ATTND_BINARY"
[ "$#" -eq 1 ] || { echo "$usage" >&2; exit 2; }
attnd="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"

docker run --rm -i -v "$attnd:/attnd:ro" docker.io/library/debian:10 bash -s <<'EOF'
set -euo pipefail
ldd --version | sed -n 1p
mkdir -p /tmp/own /root/.attn
mkfifo /tmp/ready
ATTN_DATA_DIR=/tmp/own ATTN_WS_PORT=29849 ATTN_DAEMON_READY_FD=3 /attnd daemon 3>/tmp/ready >/tmp/log 2>&1 &
daemon=$!
said=""
# The daemon signals within a second on a loaded ai-sandbox (2026-12-23).
read -r -t 60 said </tmp/ready || true
kill "$daemon" 2>/dev/null || true
wait "$daemon" || true
[ "$said" = ready ] || { echo "the Rust attnd did not start on glibc 2.28: $said" >&2; cat /tmp/log >&2; exit 1; }
echo "started on its own folder: $said"
said="$(HOME=/root ATTN_DATA_DIR=/root/.attn ATTN_WS_PORT=29849 ATTN_DAEMON_READY_FD=3 /attnd daemon 3>&1 >/dev/null 2>&1 || true)"
case "$said" in
  "error:refusing to start: "*"where an attn instance keeps its data"*) echo "refused a real attn folder: $said" ;;
  *) echo "the Rust attnd did not refuse /root/.attn: $said" >&2; exit 1 ;;
esac
[ -z "$(ls -A /root/.attn)" ] || { echo "the Rust attnd wrote into /root/.attn" >&2; exit 1; }
EOF
