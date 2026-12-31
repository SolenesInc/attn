# The attnx that the tests of its profile server start. No release has protocol 2 yet, so it is built from this commit.
readonly attnx_commit=e9f35d7e4b9229624ddae5405cf4606d7a36df6c

provide_attnx() {
  local store entry
  store="$(dirname "$(vt_cache_root)")/pinned-attnx"
  entry="$store/$attnx_commit-$(uname -m)"
  mkdir -p "$store"
  (
    lock_fd 9
    [ -x "$entry/attnx" ] || build_attnx "$store" "$entry"
  ) 9>"$store/lock" >&2 || return 1
  export ATTN_TEST_ATTNX_BIN="$entry/attnx"
}

build_attnx() (
  set -e
  local store="$1" entry="$2" source
  source="$(mktemp -d "$store/source.XXXXXX")"
  trap 'rm -rf "$source"' EXIT
  git -C "$source" init -q
  git -C "$source" fetch -q --depth 1 https://github.com/SolenesInc/attnx.git "$attnx_commit"
  git -C "$source" checkout -q FETCH_HEAD
  use_the_machines_cargo
  cd "$source"
  CARGO_TARGET_DIR="$source/target" CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p attnx --bin attnx
  mkdir "$source/built"
  mv target/debug/attnx "$source/built/attnx"
  mv "$source/built" "$entry"
)
