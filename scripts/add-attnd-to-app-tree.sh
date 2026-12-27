#!/usr/bin/env bash
# Stamps this checkout's attnd and puts it into the Linux app tree that make build-app-without-attnd built.
set -euo pipefail

[ "$#" -eq 1 ] || { echo "usage: add-attnd-to-app-tree.sh INSTANCE" >&2; exit 2; }
cd "$(dirname "${BASH_SOURCE[0]}")/.."

tree="native/target/staged/linux-tree/$(./attn instance resolve --instance "$1" --field appName)"
app_port="$(jq -r .wsPort "$tree/resources/build-identity.json")"
own_port="$(./attn instance resolve --instance "$1" --field wsPort)"
if [ "$app_port" != "$own_port" ]; then
  echo "error: the app in $tree asks for port $app_port, and instance $1 has port $own_port here" >&2
  exit 1
fi

built="$(bash scripts/lib/rust-build-store.sh provide rust-attnd)"
bash scripts/check-attnd-carries-sync.sh "$built"
make stamp-attnd BUILT="$built"
cp attnd "$tree/bin/attnd"
