#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/../../../.." && pwd)"
export PATH="$HOME/.local/bin:$HOME/.bun/bin:$HOME/.cargo/bin:/usr/local/go/bin:$PATH"
if [[ "$(uname -s)" != Linux ]]; then
  echo 'Provisioning requires a Linux guest' >&2
  exit 1
fi
. /etc/os-release
if [[ "$ID" != ubuntu || "$VERSION_ID" != 24.04 ]]; then
  echo 'The runner provisioner requires Ubuntu 24.04; use run on other preconfigured Linux guests' >&2
  exit 1
fi
sudo env DEBIAN_FRONTEND=noninteractive apt-get update -qq
sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq git curl ca-certificates unzip python3 iproute2
bun_version="$(awk '$1 == "bun" {print $2}' "$root/.tool-versions")"
if [[ "$(bun --version 2>/dev/null || true)" != "$bun_version" ]]; then
  curl -fsSL https://bun.sh/install | bash -s -- "bun-v$bun_version"
fi
sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq software-properties-common
sudo add-apt-repository -y ppa:fish-shell/release-4
sudo env DEBIAN_FRONTEND=noninteractive apt-get update -qq
mapfile -t ci_packages < <(grep -v '^#' "$root/.github/actions/setup-linux-app-deps/packages.txt")
sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq build-essential pkg-config gh dbus-x11 "${ci_packages[@]}"
# A run holds its turn on a checkout through an SSH session. Probing clients
# drops one that vanished without closing, such as a laptop gone to sleep,
# after 2 minutes instead of the 2 hours TCP keepalive takes.
if [[ -d /etc/ssh/sshd_config.d ]]; then
  printf 'ClientAliveInterval 30\nClientAliveCountMax 4\n' | sudo tee /etc/ssh/sshd_config.d/attn-linux-runner.conf >/dev/null
  sudo systemctl try-reload-or-restart ssh
fi
case "$(uname -m)" in
  aarch64) go_arch=arm64; node_arch=arm64 ;;
  x86_64) go_arch=amd64; node_arch=x64 ;;
  *) echo 'Unsupported Linux architecture' >&2; exit 1 ;;
esac
go_version="$(awk '$1 == "go" {print $2}' "$root/go.mod")"
tools="$HOME/.local/share/attn-linux-tools"
mkdir -p "$tools" "$HOME/.local/bin"
if [[ ! -x "$tools/go-$go_version/bin/go" ]]; then
  temp="$(mktemp -d)"
  curl -fsSL "https://go.dev/dl/go${go_version}.linux-${go_arch}.tar.gz" -o "$temp/go.tgz"
  go_sha="$(curl -fsSL 'https://go.dev/dl/?mode=json&include=all' | python3 -c '
import json, sys
filename = sys.argv[1]
print(next(f["sha256"] for v in json.load(sys.stdin) for f in v["files"] if f["filename"] == filename))
' "go${go_version}.linux-${go_arch}.tar.gz")"
  (cd "$temp" && printf '%s  go.tgz\n' "$go_sha" | sha256sum -c)
  tar -xzf "$temp/go.tgz" -C "$temp"
  mv "$temp/go" "$tools/go-$go_version"
  rm -rf "$temp"
fi
ln -sfn "$tools/go-$go_version/bin/go" "$HOME/.local/bin/go"
ln -sfn "$tools/go-$go_version/bin/gofmt" "$HOME/.local/bin/gofmt"
node_version="v26.12.1"
if [[ ! -d "$tools/node-$node_version" ]]; then
  temp="$(mktemp -d)"
  archive="node-$node_version-linux-$node_arch.tar.xz"
  curl -fsSL "https://nodejs.org/dist/$node_version/$archive" -o "$temp/$archive"
  curl -fsSL "https://nodejs.org/dist/$node_version/SHASUMS256.txt" -o "$temp/SHASUMS256.txt"
  (cd "$temp" && awk -v file="$archive" '$2 == file' SHASUMS256.txt | sha256sum -c)
  tar -xJf "$temp/$archive" -C "$temp"
  mv "$temp/node-$node_version-linux-$node_arch" "$tools/node-$node_version"
  rm -rf "$temp"
fi
for tool in node npm npx corepack; do
  ln -sfn "$tools/node-$node_version/bin/$tool" "$HOME/.local/bin/$tool"
done
npm install --global --prefix "$HOME/.local" pnpm@9
if ! command -v rustup >/dev/null; then
  curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
fi
rust_version="$(awk -F '"' '/^channel =/ {print $2}' "$root/rust-toolchain.toml")"
rustup toolchain install "$rust_version" --profile minimal
rustup default "$rust_version"
mbx_version="2.6.1-fork.1"
mbx_sha="18c2f00ba9ad2071b4295cd58a6b412b8b2b8bd99088a4456e210655c84f19a2"
if [[ "$(uname -m)" == x86_64 ]]; then
  if [[ ! -x "$tools/mbx-$mbx_version/mbx" ]]; then
    temp="$(mktemp -d)"
    curl -fsSL "https://github.com/victorarias/mr-boxington/releases/download/v$mbx_version/mbx-x86_64-unknown-linux-gnu.tar.gz" -o "$temp/mbx.tgz"
    (cd "$temp" && printf '%s  mbx.tgz\n' "$mbx_sha" | sha256sum -c)
    mkdir "$temp/mbx"
    tar -xzf "$temp/mbx.tgz" -C "$temp/mbx"
    mv "$temp/mbx" "$tools/mbx-$mbx_version"
    rm -rf "$temp"
  fi
  mkdir -p "$HOME/.config/mbx"
  # Two landings' builds of the daemon and the app store 3.1 GB (2026-12-27).
  # Synced checkouts have no .git, and mbx then reuses a build script's files that name another checkout.
  printf 'share_out_dir = false\nbuild_script_execution = false\n\n[gc]\nmax_total_size = "60GiB"\n' >"$HOME/.config/mbx/config.toml"
  ln -sfn "$tools/mbx-$mbx_version/mbx" "$HOME/.local/bin/mbx"
  "$tools/mbx-$mbx_version/mbx" setup --yes
fi
printf '\nRunner tools:\n'
go version
node --version
pnpm --version
bun --version
rustc --version
