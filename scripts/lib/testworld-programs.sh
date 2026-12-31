# The programs that the tests of rust/attn-testworld start.

source scripts/lib/libghostty-vt.sh
source scripts/lib/lock-fd.sh
source scripts/lib/machine-cargo.sh
source scripts/lib/pinned-attnx.sh

provide_testworld_programs() {
  provide_attnx || return 1
  local paths
  paths="$(mktemp "${TMPDIR:-/tmp}/attn-testworld-programs.XXXXXX")"
  # The package names what the Go tests need beside these programs, and this one needs nothing.
  ./scripts/test-go.sh --provide-test-binaries "$paths" -- -run '^$' ./scripts/fakeagent || { rm -f "$paths"; return 1; }
  { read -r ATTN_E2E_BIN; read -r ATTN_FAKEAGENT_BIN; read -r ATTN_TEST_PTY_HOST; read -r ATTN_FAKE_PTY_HOST_BIN; } < <(sed -n '1,3p;9p' "$paths")
  rm -f "$paths"
  export ATTN_E2E_BIN ATTN_FAKEAGENT_BIN ATTN_TEST_PTY_HOST ATTN_FAKE_PTY_HOST_BIN
}
