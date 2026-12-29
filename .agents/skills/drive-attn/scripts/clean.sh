#!/usr/bin/env bash
set -euo pipefail

tool_home=$1
read -r name < "$tool_home/instance"
[[ $tool_home =~ ^/tmp/drive-attn-toolhome\.[a-zA-Z0-9]+$ ]] || exit 2
if [[ ${2:-} = --stop-emulator ]]; then
  [[ -s $tool_home/emulator ]] || exit 0
  read -r emulator < "$tool_home/emulator"
  if cmp -s /proc/self/cgroup "/proc/$emulator/cgroup"; then
    signal=TERM
    [[ -e $tool_home/env ]] || signal=KILL
    kill -"$signal" "$emulator" && pidwait -F "$tool_home/emulator" || [[ ! -e /proc/$emulator ]]
  fi
  if [[ -S $tool_home/adb ]]; then
    ADB_SERVER_SOCKET=localfilesystem:$tool_home/adb "${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb" kill-server
  fi
  exit 0
fi
env_file=/tmp/drive-attn-$name.env
if ! [[ $env_file -ef $tool_home/env ]]; then
  rm -rf "$tool_home"
  exit 0
fi
report() {
  local status=$?
  cat "$tool_home/cleanup.log" >&3 || true
  if [[ $status = 0 ]]; then rm -rf "$tool_home"; fi
}
exec 3>&1 > "$tool_home/cleanup.log" 2>&1
trap report EXIT
. "$tool_home/base"
outposts=$(./attn daemon ensure > /dev/null && wsctl outposts | jq -r '.outposts[].destination | select(. != "")') || {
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
rm "$env_file"
echo "drive-attn: cleaned $name and removed $env_file"
