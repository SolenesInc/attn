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

# 2026-12-27: attnd and its tests take 11 GB, and each change of a dependency or of the profile adds a set. After a day with
# three of them the folder held 33 GB on oma and 41 on ai-sandbox.
# A Mac has less disk to give. There the folder held 32 GB after such a day: 8 were superseded state, and one gate needs 11.
gate_clone_limit_gb=$([ "$(uname -s)" = Darwin ] && echo 25 || echo 64)

first_gate_clone_for() { echo "$(dirname "$(vt_cache_root)")/gate-clone-$1-$(use_the_machines_cargo && echo "$machine_cargo")"; }

# build-main-attnd builds main in the first clones while no gate uses them. While it holds a clone, the clone's lock file
# names its process group, and all of its processes keep file descriptor 5 open. So a gate can stop it at once, and gets
# the lock when the last of them has ended. Whoever takes a lock writes its file anew before another may read it. So a
# gate never stops a group that an earlier build left there: its number can belong to another program by then.
one_at_a_time_from_here() {
  mkdir -p "$(dirname "$1")"
  exec 5>"$1.choice"
  lock_fd 5
}

build_main_in_a_free_gate_clone() {
  local purpose="$1" main_at="$2"
  shift 2
  gate_clone="$(first_gate_clone_for "$purpose")"
  gate_worktree="$gate_clone"
  one_at_a_time_from_here "$gate_clone"
  exec 9<>"$gate_clone.lock"
  if ! lock_fd 9 -n; then
    echo "a gate uses $gate_clone, so main is not built there"
    exec 5>&- 9>&-
    return 0
  fi
  echo $$ >"$gate_clone.lock"
  exec 5>&9
  switch_gate_clone "$main_at" refs/heads/main
  in_gate_clone . "$@"
  : >"$gate_clone.lock"
  exec 5>&- 9>&-
}

stop_the_build_of_main() {
  local group=""
  read -r group <"$gate_clone.lock" || true
  [ -n "$group" ] && kill -KILL -- "-$group" 2>/dev/null || return 1
  lock_fd 9
  echo "land: stopped the background build of main in $gate_clone, which this gate takes over"
}

# A gate keeps its clone while its tests run. 2026-12-27, one clone for each purpose: the second of two gates on a machine
# waited 208 and 526 s, longer than its own builds took.
take_a_gate_clone() {
  local first="$1"
  one_at_a_time_from_here "$first"
  for gate_clone in "$first" "$first-2"; do
    exec 9<>"$gate_clone.lock"
    if lock_fd 9 -n || stop_the_build_of_main; then
      : >"$gate_clone.lock"
      exec 5>&-
      return 0
    fi
  done
  exec 5>&-
  gate_clone="$first"
  exec 9<>"$gate_clone.lock"
  echo "land: other gates use both of this machine's clones ($gate_clone and $gate_clone-2), so this one waits for the first"
  timed_step "wait for $(basename "$gate_clone")" lock_fd 9
  : >"$gate_clone.lock"
}

# Takes one of the machine's two clones for <purpose>, on the HEAD of this worktree. It stays taken until file descriptor 9 is closed.
enter_gate_clone() {
  gate_worktree="$(git rev-parse --show-toplevel)"
  take_a_gate_clone "$(first_gate_clone_for "$1")"
  note_gate_clone "$gate_clone"
  switch_gate_clone "$gate_worktree" HEAD
}

switch_gate_clone() {
  local origin
  switch_clone "$gate_clone" "$1" "$2"
  # Receipts of tests name the repository by its origin.
  ! origin="$(git remote get-url origin 2>/dev/null)" || git -C "$gate_clone" remote set-url origin "$origin"
  [ ! -e "$gate_clone/rust/target/.takes-shared-crates" ] || rm -rf "$gate_clone/rust/target"
  keep_targets_up_to "$gate_clone_limit_gb" "$gate_clone"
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

processes_ended_for_memory() { awk '$1 == "oom_kill" { print $2 }' /proc/vmstat 2>/dev/null || true; }

# When the memory runs out, Linux ends a build of a gate before any agent, and build-main-attnd's before a gate's.
offer_this_shell_for_memory() { [ ! -w /proc/self/oom_score_adj ] || [ "$(cat /proc/self/oom_score_adj)" -gt 500 ] || echo 500 >/proc/self/oom_score_adj; }

# Runs a command in a folder of the clone. What it prints names the files of this worktree.
in_gate_clone() {
  local folder="$1" status=0 ended
  shift
  ended="$(processes_ended_for_memory)"
  (offer_this_shell_for_memory && use_the_machines_cargo && cd "$gate_clone/$folder" && ATTN_RUST_ATTND_IN_PLACE="$gate_clone" "$@" 8>&- 9>&-) 2>&1 | sed "s|$gate_clone/|$gate_worktree/|g" || status=$?
  if [ "$status" != 0 ] && [ "$(processes_ended_for_memory)" != "$ended" ]; then
    echo "land: this machine ran out of memory and Linux ended a process while this ran: $*" >&2
  fi
  return "$status"
}
