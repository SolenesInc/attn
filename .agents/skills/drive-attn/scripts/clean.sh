#!/usr/bin/env bash
set -euo pipefail

name=${1:?usage: clean.sh <name>}
env_file=/tmp/drive-attn-$name.env

. "$env_file"
outposts=$(./attn daemon ensure > /dev/null && ./scripts/blood run wsctl.main -- outposts | jq -r '.outposts[].destination | select(. != "")') || {
  outposts=
  echo "drive-attn: could not read $name's outposts from its daemon; on each outpost, run \`ATTN_INSTANCE=$name ~/.local/share/attn-outpost-instances/$name/attn instance clean $name\` and remove that folder" >&2
}
./attn instance clean "$name"
for destination in $outposts; do
  if ssh -o BatchMode=yes -o ConnectTimeout=10 "$destination" bash -s -- "$name" <<'EOF'
set -euo pipefail
export ATTN_INSTANCE=$1
install=~/.local/share/attn-outpost-instances/$1
if [ -x "$install/attn" ]; then "$install/attn" instance clean "$1"; fi
rm -rf "$install"
EOF
  then
    echo "drive-attn: cleaned $name on $destination"
  else
    echo "drive-attn: could not clean $name on $destination; there, run \`ATTN_INSTANCE=$name ~/.local/share/attn-outpost-instances/$name/attn instance clean $name\` and remove that folder" >&2
  fi
done
pnpm --dir app run real-app:mock-github stop
rm -rf "$ATTN_TOOL_HOME"
rm "$env_file"
echo "drive-attn: cleaned $name and removed $env_file"
