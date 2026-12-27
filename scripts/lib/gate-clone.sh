# All gates of a machine build Rust in clones that the machine keeps. Git writes only the files that differ from the last
# gate's commit, so Cargo compiles only those and what depends on them. In a new worktree it starts from nothing.
# 2026-12-27, landing-runner, from nothing, six landings on, and after a small edit: make check-rust's clippy 138, 64 and
# 8 s; the tests of attnd, attn-harness and attn-transcript 244, 96 and 18 s; the debug attnd after them 187, 73 and 14 s.

gate_clone_lib="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "$gate_clone_lib/libghostty-vt.sh"
source "$gate_clone_lib/lock-fd.sh"
source "$gate_clone_lib/machine-cargo.sh"
source "$gate_clone_lib/machine-clone.sh"
source "$gate_clone_lib/rust-build-turn.sh"
source "$gate_clone_lib/gate-steps.sh"

# 2026-12-27: clippy of one version takes 5.5 GB, the tests and attnd of three versions 15 GB. mbx has a limit of its own
# for the folder that it puts behind a link.
gate_clone_limit_gb=32

wait_for_the_gate_clone() {
  mkdir -p "$(dirname "$gate_clone")"
  exec 9>"$gate_clone.lock"
  lock_fd 9 -n && return 0
  echo "land: another gate uses this machine's clone for gates ($gate_clone), so this one waits for it"
  timed_step "wait for $(basename "$gate_clone")" lock_fd 9
}

# Takes the machine's clone for <purpose>, on the HEAD of this worktree. It stays taken until file descriptor 9 is closed.
enter_gate_clone() {
  local origin
  gate_worktree="$(git rev-parse --show-toplevel)"
  gate_clone="$(dirname "$(vt_cache_root)")/gate-clone-$1-$(use_the_machines_cargo && echo "$machine_cargo")"
  wait_for_the_gate_clone
  switch_clone "$gate_clone" "$gate_worktree" HEAD
  # Receipts of tests name the repository by its origin.
  ! origin="$(git remote get-url origin 2>/dev/null)" || git -C "$gate_clone" remote set-url origin "$origin"
  empty_target_over "$gate_clone_limit_gb" "$gate_clone"
}

# Take the clone first and then this turn, and end it before the tests run.
take_the_rust_build_turn() {
  rust_builds_take_turns || return 0
  exec 8>"$(rust_build_turn_lock)"
  lock_fd 8 -n && return 0
  echo "land: another build of Rust runs on this machine and less than $memory_for_two_rust_builds_gb GB of memory are free, so this one waits for its turn"
  timed_step "wait for the Rust build turn" lock_fd 8
}
end_the_rust_build_turn() { exec 8>&-; }

# Runs a command in a folder of the clone. What it prints names the files of this worktree.
in_gate_clone() {
  local folder="$1"
  shift
  (use_the_machines_cargo && cd "$gate_clone/$folder" && ATTN_RUST_ATTND_IN_PLACE="$gate_clone" "$@" 8>&- 9>&-) 2>&1 | sed "s|$gate_clone/|$gate_worktree/|g"
}
