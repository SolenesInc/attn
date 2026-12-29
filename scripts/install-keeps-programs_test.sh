#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-install-test.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT
export XDG_CACHE_HOME="$work/cache"
PATH="$(dirname "$(cd "$root" && rustup which cargo)"):$PATH"
platform="$(go env GOHOSTOS)_$(go env GOHOSTARCH)"
repo="$work/repo"

mkdir -p "$repo/scripts/lib" "$repo/pty-host/src" "$repo/third_party/ghostty-vt/$platform/"{lib,include}
cp "$root/Makefile" "$root/go-cgo-cflags" "$root/rust-toolchain.toml" "$repo/"
cp "$root/scripts/lib/"{rust-build-store,kiln,libghostty-vt,sha256,lock-fd,machine-cargo,rust-build-turn}.sh "$repo/scripts/lib/"
printf 'fixture\n' >"$repo/ghostty-vt.pin"
printf '#!/usr/bin/env bash\necho format\n' >"$repo/scripts/snapshot-format.sh"
printf '[package]\nname = "attn-pty-host"\nversion = "0.0.0"\nedition = "2021"\n' >"$repo/pty-host/Cargo.toml"
printf 'fn main() { println!("host of {}", env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT")); }\n' >"$repo/pty-host/src/main.rs"
(cd "$repo/pty-host" && cargo generate-lockfile --offline -q)

printf '#!/usr/bin/env bash\n[[ "$*" != *"update start"* ]] || exit 3\n' >"$repo/attnd"
cat >"$repo/scripts/build-app-instance.sh" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
[[ -x pty-host/target/release/attn-pty-host ]] || { echo 'the PTY host was not built in the checkout, so this test empties nothing' >&2; exit 1; }
rm -rf pty-host/target
mkdir -p staged
cp "$ATTN_PTY_HOST_BIN" staged/attn-pty-host
SH
printf '#!/usr/bin/env bash\ncp staged/attn-pty-host installed\n' >"$repo/scripts/install-app-tree.sh"
chmod +x "$repo/attnd" "$repo/scripts/"*.sh

env -u ATTN_INSTANCE make -C "$repo" install INSTANCE=swept VERSION=0 GIT_COMMIT=0 BUILD_TIME=0 SOURCE_FINGERPRINT=0 \
  -o build -o ensure-codesign-identity -o "third_party/ghostty-vt/$platform/lib/libghostty-vt.a" >"$work/install.log" 2>&1 ||
  { cat "$work/install.log"; echo 'an install failed because a sweep emptied the target folder of a program it had built' >&2; exit 1; }
[[ "$("$repo/installed")" == 'host of format' ]]
echo 'install keeps its programs: OK'
