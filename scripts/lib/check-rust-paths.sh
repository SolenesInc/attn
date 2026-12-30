# What make check-rust reads, among the paths of the group rust in scripts/landing-tests. That group also names what only
# the tests of the Rust daemon read. A path that neither list below names counts as read.
# 2026-12-27, from the dep-info and the build scripts' rerun-if-changed of a clippy of 98aff1181b: it read none of the
# files under paths_check_rust_never_reads, and two paths outside the group. The compiler's version and the first command
# of make check-rust are not in dep-info.
paths_check_rust_never_reads='^pty-host/|^ghostty-vt\.pin$|^scripts/lib/rust-build-store\.sh$|^internal/.*\.go$|^internal/sdkparity/'
paths_check_rust_also_reads='^rust/attnd-linked/bridge-transport/|^native/crates/attn-ui/src/icon\.rs$|^rust-toolchain\.toml$|^scripts/(cargo-feature-drift|check-attnd-(crates|unit-tests)|rust-(profile-store|saved-paths))$'

# Succeeds when make check-rust reads one of the files named on standard input.
check_rust_reads_one() {
  local group
  group="$(awk '$1 == "group" && $2 == "rust" { print $3 }' scripts/landing-tests)"
  grep -E "$group|$paths_check_rust_also_reads" | grep -vE "$paths_check_rust_never_reads" >/dev/null
}

check_workspace_lints_reads_one() {
  grep -E '^(rust|native|cli)/(.*/)?Cargo\.toml$|^blood/rustlints/|^(workspace\.blood|package\.lock|scripts/blood|rust-toolchain\.toml)$' >/dev/null
}
