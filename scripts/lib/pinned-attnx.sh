# The attnx that the tests of its profile server start. No release has protocol 2 yet, so it is built from this commit.
readonly attnx_commit=108b34d1767971a776593ff8d609d43ff7f67246
# The newest release, which speaks protocol 1, and the digests in its attnx.json.
readonly attnx_release=0.1.13


# Bash ignores `set -e` in what stands before `||`, as these do, so each step names the next with `&&`.
provide_attnx() {
  local store entry released
  store="$(dirname "$(vt_cache_root)")/pinned-attnx"
  entry="$store/$attnx_commit-$(uname -m)"
  released="$store/$attnx_release-$(uname -s)-$(uname -m)"
  mkdir -p "$store" || return 1
  (
    lock_fd 9 &&
      { [ -x "$released/attnx" ] || fetch_released_attnx "$store" "$released"; } &&
      { [ -x "$entry/attnx" ] || build_attnx "$store" "$entry"; }
  ) 9>"$store/lock" >&2 || return 1
  export ATTN_TEST_ATTNX_BIN="$entry/attnx" ATTN_TEST_RELEASED_ATTNX_BIN="$released/attnx"
}

fetch_released_attnx() (
  store="$1" entry="$2"
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) machine=linux-amd64 digest=caeda34d8a234e5d9a189abd740251c793b72769655be26e2d9b95e0464da03f ;;
    Linux-aarch64) machine=linux-arm64 digest=3f42c99fb21e117fe45f08214ff37709e8ec4cb6d993c65cdccc36729082124f ;;
    Darwin-x86_64) machine=darwin-amd64 digest=1e9b9427a5de2d45f838ea7ea4c3f6ae96ef3a83101df04b7919d634852895a3 ;;
    Darwin-arm64) machine=darwin-arm64 digest=a734d0455fca3782181512041617344c722239f91c40a14533778eb2f712a156 ;;
  esac
  got="$(mktemp -d "$store/release.XXXXXX")" || exit 1
  trap 'rm -rf "$got"' EXIT
  curl -fsSL -o "$got/archive" "https://github.com/SolenesInc/attnx/releases/download/v$attnx_release/attnx-$machine.tar.gz" &&
    [ "$(openssl dgst -sha256 -r "$got/archive" | cut -d' ' -f1)" = "$digest" ] &&
    mkdir "$got/program" &&
    tar -xzf "$got/archive" -C "$got/program" &&
    [ -x "$got/program/attnx" ] &&
    mv "$got/program" "$entry"
)

build_attnx() (
  store="$1" entry="$2"
  source="$(mktemp -d "$store/source.XXXXXX")" || exit 1
  trap 'rm -rf "$source"' EXIT
  git -C "$source" init -q &&
    git -C "$source" fetch -q --depth 1 https://github.com/SolenesInc/attnx.git "$attnx_commit" &&
    git -C "$source" checkout -q FETCH_HEAD &&
    use_the_machines_cargo &&
    cd "$source" &&
    CARGO_TARGET_DIR="$source/target" CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p attnx --bin attnx &&
    mkdir "$source/built" &&
    mv target/debug/attnx "$source/built/attnx" &&
    mv "$source/built" "$entry"
)
