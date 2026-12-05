#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
base="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rune-bump-test.XXXXXX")" && pwd)"
trap 'rm -rf "$base"' EXIT
PATH="$(rustc --print sysroot)/bin:$PATH"

# gh answers for the fork's tests workflow from $FAKE_GH: the run's jobs from linux.json and
# macos.json, filtered by jq as gh --jq does, and a job's log from <job id>/suite.log and
# <job id>/fork.log, the logs of its steps suite and fork, unless <job id>/unreadable exists. ssh
# stands for the Mac: reachable when $FAKE_MAC/reachable exists, and its macOS VM prints
# $FAKE_MAC/vm.out and exits with $FAKE_MAC/vm.exit.
mkdir -p "$base/bin"
cat >"$base/bin/gh" <<'EOF'
#!/usr/bin/env bash
case "$1 $2" in
  "workflow run") echo "$*" >>"$FAKE_GH/dispatched"; echo "https://github.com/SolenesInc/rune/actions/runs/7" ;;
  "run watch" | "run cancel") ;;
  "api repos/SolenesInc/rune/actions/runs/7/jobs")
    [ "$3" = --jq ] && jq -s '{jobs: .}' "$FAKE_GH/linux.json" "$FAKE_GH/macos.json" | jq -r "$4" ;;
  "run view")
    job="$(sed -E 's/.*--job ([0-9]+).*/\1/' <<<"$*")"
    [ ! -f "$FAKE_GH/$job/unreadable" ] || exit 1
    echo $'test\tSet up job\t2026-12-04T00:00:00.0000000Z Runner Image'
    for step in suite fork; do
      sed "s/^/test\t$step\t2026-12-04T00:00:00.0000000Z /" "$FAKE_GH/$job/$step.log"
    done ;;
  *) echo "fake gh: $*" >&2; exit 1 ;;
esac
EOF
cat >"$base/bin/ssh" <<'EOF'
#!/usr/bin/env bash
[ -f "$FAKE_MAC/reachable" ] || exit 255
[ "${!#}" != true ] || exit 0
cat >"$FAKE_MAC/script"
cat "$FAKE_MAC/vm.out"
exit "$(cat "$FAKE_MAC/vm.exit" 2>/dev/null || echo 0)"
EOF
chmod +x "$base/bin/gh" "$base/bin/ssh"
PATH="$base/bin:$PATH"
export CARGO_HOME="$base/cargo-home"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

# The macOS job of SolenesInc/rune's run 47381744788, which GitHub cancelled without giving it a
# runner, and a job that ran, in the shape of the run 47378776253's macOS job, with the steps the
# fork's scripts/ci.sh defines.
never_ran='{"check_run_url":"https://api.github.com/repos/SolenesInc/rune/check-runs/145211421628","completed_at":"2026-12-04T17:19:12Z","conclusion":"cancelled","created_at":"2026-12-04T16:57:42Z","head_branch":"rune-bump/c76c70e2e6ed29ca2bb174582b6810eedf5b64fd","head_sha":"c76c70e2e6ed29ca2bb174582b6810eedf5b64fd","html_url":"https://github.com/SolenesInc/rune/actions/runs/47381744788/job/145211421628","id":145211421628,"labels":["macos-15"],"name":"test (macos-15)","node_id":"CR_kwDOVnPxNs8AAAAhz0ZzvA","run_attempt":1,"run_id":47381744788,"run_url":"https://api.github.com/repos/SolenesInc/rune/actions/runs/47381744788","runner_group_id":0,"runner_group_name":"","runner_id":0,"runner_name":"","started_at":"2026-12-04T16:57:42Z","status":"completed","steps":[],"url":"https://api.github.com/repos/SolenesInc/rune/actions/jobs/145211421628","workflow_name":"fork tests"}'
ran() {
  printf '{"completed_at":"2026-12-04T17:31:17Z","conclusion":"%s","id":%s,"labels":["%s"],"name":"test (%s)","run_id":7,"runner_group_name":"GitHub Actions","runner_id":1000159941,"runner_name":"GitHub Actions 1000159941","status":"completed","steps":[{"conclusion":"success","name":"Set up job","number":1,"status":"completed"},{"conclusion":"%s","name":"suite","number":6,"status":"completed"},{"conclusion":"%s","name":"fork","number":7,"status":"completed"},{"conclusion":"success","name":"Complete job","number":13,"status":"completed"}],"workflow_name":"fork tests"}\n' "$3" "$2" "$1" "$1" "$4" "$5"
}
linux_job() { echo "$1" >"$work/gh/linux.json"; }
macos_job() { echo "$1" >"$work/gh/macos.json"; }
# Writes the macOS VM's output: each step's lines from suite.log and fork.log, then its conclusion.
vm_run() {
  { echo "macOS VM: macvm-1"
    sed $'s/^/suite\t/' "$work/gh/2/suite.log"; printf 'conclusion\tsuite\t%s\n' "$1"
    sed $'s/^/fork\t/' "$work/gh/2/fork.log"; printf 'conclusion\tfork\t%s\n' "$2"
  } >"$work/mac/vm.out"
}

case_name=""
api='pub fn answer() -> u32 { 42 }
pub fn greeting() -> &'"'"'static str { "hi" }'
fail() { echo "rune-bump ($case_name): $*" >&2; cat "$work/out" >&2; exit 1; }

commit() { git -C "$1" add -A && git -C "$1" commit -qm "$2"; }

write_crate() {
  local dir="$1" name="$2" body="$3"
  mkdir -p "$dir/crates/$name/src"
  printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n' "$name" >"$dir/crates/$name/Cargo.toml"
  printf '%s\n' "$body" >"$dir/crates/$name/src/lib.rs"
}

# A Rune with four crates and a [patch.crates-io] that patches nothing it uses,
# forked into a main branch that carries one change with its fork tests: tests
# whose path contains fork_, in a fork_ file, a fork_ module or a fork_ function.
setup() {
  case_name="$1"
  work="$base/$1"
  mkdir -p "$work"
  : >"$work/out"
  mkdir -p "$work/gh" "$work/mac"
  mkdir -p "$work/gh/1" "$work/gh/2"
  linux_job "$(ran ubuntu-24.04 1 success success success)"
  printf 'test tests::an_upstream_test_holds ... ok\n' >"$work/gh/1/suite.log"
  printf 'test tests::fork_holds_on_linux ... ok\n' >"$work/gh/1/fork.log"
  macos_job "$(ran macos-15 2 success success success)"
  printf 'test tests::an_upstream_test_holds ... ok\nfork_launcher_panel_hide: skipped (set RUNE_GUI_TESTS=1 in a GUI session)\n' >"$work/gh/2/suite.log"
  printf 'test tests::fork_holds_on_macos ... ok\nfork_launcher_panel_hide: ok\n' >"$work/gh/2/fork.log"
  local up="$work/upstream-src"
  git init -q -b dev "$up"
  printf '[workspace]\nmembers = ["crates/*"]\nexclude = ["vendor"]\nresolver = "2"\n\n[patch.crates-io]\nwinit = { path = "vendor/winit" }\n' >"$up/Cargo.toml"
  write_crate "$up" rune 'mod api;
pub use api::*;
#[cfg(test)]
mod tests {
    #[test]
    fn an_upstream_test() { panic!("ran a test that is not the fork'"'"'s"); }
}'
  printf '%s\n' "$api" >"$up/crates/rune/src/api.rs"
  write_crate "$up" rune-kit 'pub fn kit() -> u32 { 1 }'
  printf '\n[features]\nmarkdown = []\nmermaid = ["markdown"]\n' >>"$up/crates/rune-kit/Cargo.toml"
  write_crate "$up" rune-mermaid 'pub fn shapes() -> u32 { 3 }'
  write_crate "$up" rune-perf 'pub fn frames() -> u32 { 4 }'
  mkdir -p "$up/vendor/winit/src"
  printf '[package]\nname = "winit"\nversion = "0.30.0"\nedition = "2021"\n' >"$up/vendor/winit/Cargo.toml"
  : >"$up/vendor/winit/src/lib.rs"
  commit "$up" "Rune"
  git clone -q --bare "$up" "$work/upstream.git"
  git clone -q --bare "$up" "$work/fork.git"

  local patch="$work/patch"
  git clone -q -b dev "$work/fork.git" "$patch"
  git -C "$patch" checkout -q -b main
  printf '#[cfg(test)]\nmod fork_tests;\n' >>"$patch/crates/rune/src/lib.rs"
  cat >"$patch/crates/rune/src/fork_tests.rs" <<'EOF'
#[test]
fn the_answer_holds() { assert_eq!(super::answer(), 42); }
#[test]
#[should_panic(expected = "never 41")]
fn a_wrong_answer_panics() { assert!(super::answer() != 42, "never 41"); }
EOF
  cat >>"$patch/crates/rune-kit/src/lib.rs" <<'EOF'
#[cfg(test)]
mod fork_tests {
    #[test]
    fn the_kit_holds() { assert_eq!(super::kit(), 1); }
    #[cfg(feature = "mermaid")]
    #[test]
    fn a_diagram_draws() {}
}
EOF
  mkdir -p "$patch/crates/rune-kit/tests/kit"
  printf 'mod fork_menus;\nmod menus;\n' >"$patch/crates/rune-kit/tests/kit/main.rs"
  printf '#[test]\nfn a_menu_opens() { assert_eq!(rune_kit::kit(), 1); }\n' >"$patch/crates/rune-kit/tests/kit/fork_menus.rs"
  printf '#[test]\nfn a_menu_never_runs() { panic!("ran a test that is not the fork'"'"'s"); }\n' >"$patch/crates/rune-kit/tests/kit/menus.rs"
  cat >>"$patch/crates/rune-mermaid/src/lib.rs" <<'EOF'
#[cfg(test)]
mod tests {
    #[test]
    fn fork_the_shapes_hold() {
        assert_eq!(super::shapes(), 3);
    }
}
EOF
  mkdir -p "$patch/scripts"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >>"$TMPDIR/through-test-sh"\nexec cargo test "$@"\n' >"$patch/scripts/test.sh"
  printf '#!/usr/bin/env bash\nexec scripts/test.sh -p rune -p rune-kit --features rune-kit/markdown,rune-kit/mermaid -p rune-mermaid --tests -- fork_ "$@"\n' >"$patch/scripts/fork-tests.sh"
  chmod +x "$patch/scripts/test.sh" "$patch/scripts/fork-tests.sh"
  printf '# The fork\n\nIts tests are its ledger.\n' >"$patch/FORK.md"
  commit "$patch" "Patch the answer"
  git -C "$patch" push -q origin main
  old_main="$(git -C "$patch" rev-parse HEAD)"

  git clone -q "$work/fork.git" "$work/clone"

  attn="$work/attn"
  mkdir -p "$attn/scripts"
  git init -q -b main "$attn"
  cp "$root/scripts/rune-bump" "$attn/scripts/"
  local source="file://$work/fork.git"
  mkdir -p "$attn/native"
  printf '[workspace]\nmembers = ["crates/*"]\nresolver = "2"\n\n[workspace.dependencies]\nrune = { git = "%s", rev = "%s" }\nrune-kit = { git = "%s", rev = "%s" }\n\n[patch.crates-io]\nwinit = { git = "%s", rev = "%s" }\n' \
    "$source" "$old_main" "$source" "$old_main" "$source" "$old_main" >"$attn/native/Cargo.toml"
  write_crate "$attn/native" app '#[test]
fn greets() { assert_eq!(rune::greeting(), "hi"); assert_eq!(rune_kit::kit(), 1); }'
  printf '\n[dependencies]\nrune = { workspace = true }\nrune-kit = { workspace = true }\n' >>"$attn/native/crates/app/Cargo.toml"
  printf 'test-native:\n\tcd native && cargo test --workspace --locked\n' >"$attn/Makefile"
  (cd "$attn/native" && cargo generate-lockfile -q)
  commit "$attn" "attn"
  git clone -q --bare "$attn" "$work/attn.git"
  git -C "$attn" remote add origin "$work/attn.git"
}

upstream_commit() {
  local up="$work/upstream-src"
  [ -z "${2-}" ] || printf '%s\n' "$2" >"$up/crates/rune/src/api.rs"
  [ -z "${3-}" ] || printf '%s\n' "$3" >>"$up/Cargo.toml"
  commit "$up" "$1"
  git -C "$up" push -q "$work/upstream.git" dev
  git -C "$up" rev-parse HEAD
}

# Pushes a branch of the fork's main that merges upstream's dev, as a sync does.
sync_branch() {
  local src="$work/$1-src"
  git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" checkout -q -b "$1"
  git -C "$src" pull -q --no-rebase --no-edit "$work/upstream.git" dev
  git -C "$src" push -q origin "$1"
}
upstream_dev() { git -C "$work/upstream.git" rev-parse dev; }

# Changes Rune's code in a clone of the fork at $1 and commits it. Unless told
# not to, the same commit extends a fork test.
change() {
  echo "// $2" >>"$1/crates/rune/src/lib.rs"
  [ "${3-}" = untested ] || echo "// $2" >>"$1/crates/rune/src/fork_tests.rs"
  commit "$1" "$2"
}

# Commits a change to the fork's main through a clone of it.
fork_change() {
  local src="$work/main-src"
  [ -d "$src" ] || git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" pull -q --ff-only
  change "$src" "$@"
  git -C "$src" push -q origin main
}

# Clones the fork's main into $work/<branch>-src on a new branch.
branch_from_main() {
  git clone -q -b main "$work/fork.git" "$work/$1-src"
  git -C "$work/$1-src" checkout -q -b "$1"
}

bump() {
  (cd "$work/attn" && TMPDIR="$work" RUNE_UPSTREAM="$work/upstream.git" RUNE_FORK="$work/fork.git" RUNE_CLONE="$work/clone" \
    RUNE_LOCK="$work/lock" FAKE_GH="$work/gh" FAKE_MAC="$work/mac" scripts/rune-bump "$@") >"$work/out" 2>&1
}

# A sync whose bump reaches the fork's tests on macOS.
macos_case() {
  setup "$1"
  upstream_commit "Upstream adds newer" "$api
pub fn newer() {}" >/dev/null
  sync_branch sync
  old_main="$(fork_rev main)"
}
refused_on_macos() {
  bump --branch sync && fail "$1"
  [ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though $1"
  pin_unchanged || fail "moved the pin though $1"
}

fork_rev() { git -C "$work/fork.git" rev-parse "$1"; }
pinned() { grep -oE 'rev = "[0-9a-f]{40}"' "$work/attn/native/Cargo.toml" | cut -d'"' -f2 | sort -u; }
pin_unchanged() { git -C "$work/attn" diff --quiet; }
candidates() { git -C "$work/fork.git" for-each-ref --format='%(refname)' refs/heads/rune-bump; }

setup sync
upstream_commit "Upstream adds newer" "$api
pub fn newer() {}" >/dev/null
upstream_commit "Upstream adds newest" "$api
pub fn newer() {}
pub fn newest() {}" >/dev/null
sync_branch sync
bump --branch sync || fail "a sync failed"
git -C "$work/fork.git" merge-base --is-ancestor "$old_main" main || fail "rewrote the fork's main instead of adding to it"
git -C "$work/fork.git" merge-base --is-ancestor "$(upstream_dev)" main || fail "did not bring upstream's dev into main"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin the new main"
grep -qF "$(fork_rev main)" "$work/attn/native/Cargo.lock" || fail "did not move native/Cargo.lock to the new main"
[ -n "$(git -C "$work/attn" status --porcelain -- native/Cargo.toml native/Cargo.lock)" ] || fail "committed the pin move"
[ -f "$work/through-test-sh" ] || fail "ran the fork's tests without its scripts/test.sh"
grep -qF "ok fork_tests::the_answer_holds" "$work/out" || fail "did not run a test in a fork_ file"
grep -qF "ok fork_tests::a_wrong_answer_panics" "$work/out" || fail "missed a should_panic fork test"
grep -qF "ok fork_tests::a_diagram_draws" "$work/out" || fail "missed a fork test behind rune-kit's features"
grep -qF "ok tests::fork_the_shapes_hold" "$work/out" || fail "missed a fork test named by its function"
grep -qF "ok fork_menus::a_menu_opens" "$work/out" || fail "missed a fork test in an integration target"
grep -qF "an_upstream_test" "$work/out" && fail "ran a test whose path has no fork_"
grep -qF "a_menu_never_runs" "$work/out" && fail "ran an integration test whose path has no fork_"
grep -qF "rune-bump: 6 fork tests passed" "$work/out" || fail "did not count the fork tests that passed"
grep -qF -- "--ref rune-bump/$(fork_rev main)" "$work/gh/dispatched" || fail "did not run the fork's tests workflow on the candidate"
grep -qF "rune-bump: 2 fork tests passed on macOS in https://github.com/SolenesInc/rune/actions/runs/7" "$work/out" || fail "refused a green macOS job whose suite step skipped the fork GUI suite its fork step ran"
grep -qF "rune-bump: the whole suite passed on macOS in https://github.com/SolenesInc/rune/actions/runs/7" "$work/out" || fail "did not check the macOS job's suite step"
grep -qF "rune-bump: the whole suite passed on Linux in https://github.com/SolenesInc/rune/actions/runs/7" "$work/out" || fail "did not check the Linux job's suite step"
grep -qF "rune-bump: 1 fork tests passed on Linux in https://github.com/SolenesInc/rune/actions/runs/7" "$work/out" || fail "did not check the Linux job's fork step"
grep -qE "test result: ok. 1 passed" "$work/out" || fail "did not show the native suite's result"

setup broken-sync
upstream_commit "Upstream changes the answer" 'pub fn answer() -> u32 { 41 }
pub fn greeting() -> &'"'"'static str { "hi" }' >/dev/null
sync_branch sync
bump --branch sync && fail "landed a sync that fails a fork test"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed a main whose fork tests fail"
pin_unchanged || fail "moved the pin after the fork's tests failed"
grep -qF "run the fork's tests here failed" "$work/out" || fail "did not name the step that failed"
grep -qF "assertion" "$work/out" || fail "did not show the failing test's output"

setup no-fork-tests
branch_from_main lost
sed -i.bak 's/-- fork_/-- not_a_fork_name_/' "$work/lost-src/scripts/fork-tests.sh" && rm "$work/lost-src/scripts/fork-tests.sh.bak"
commit "$work/lost-src" "Filter the fork's tests by another name"
git -C "$work/lost-src" push -q origin lost
bump --branch lost && fail "accepted a main whose fork tests ran no test"
grep -qF "ran no test whose path contains fork_" "$work/out" || fail "did not say no fork test ran"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though no fork test ran"

setup untested
fork_change "Fix with its test"
bump --rev "$(fork_rev main)" || fail "refused a main whose commit extends a fork test"
git -C "$work/attn" checkout -q -- native
src="$work/main-src"
sed -i.bak 's/assert_eq!(super::shapes(), 3);/assert_eq!(super::shapes(), 3, "three shapes");/' "$src/crates/rune-mermaid/src/lib.rs" && rm "$src/crates/rune-mermaid/src/lib.rs.bak"
commit "$src" "Say what a fork test checks"
{
  printf '#[cfg(test)]\nmod big_tests {\n    #[test]\n    fn fork_big_holds() {}\n}\npub fn big() {\n'
  for i in $(seq 4000); do echo "    // line $i of a change whose diff outgrows a pipe's buffer"; done
  echo '}'
} >>"$src/crates/rune/src/lib.rs"
commit "$src" "A big change with its fork test"
printf '\nA note.\n' >>"$src/FORK.md"
commit "$src" "Note on FORK.md alone"
git -C "$src" push -q origin main
bump --rev "$(fork_rev main)" || fail "refused a commit that changes a fork_ function's body, a big one that adds one, or one that changes no crate"
git -C "$work/attn" checkout -q -- native
fork_change "Untested fix" untested
bump --rev "$(fork_rev main)" && fail "pinned a main with a commit that adds no fork test"
grep -qF "add or change no fork test" "$work/out" || fail "did not say a commit adds no fork test"
grep -qF "Untested fix" "$work/out" || fail "did not name the commit that adds no fork test"
grep -qF "Fix with its test" "$work/out" && fail "named a commit that extends a fork test"
pin_unchanged || fail "moved the pin though a commit adds no fork test"
git -C "$src" reset -q --hard HEAD^
picked="$(upstream_commit "Upstream adds newer" "$api
pub fn newer() {}")"
git -C "$src" fetch -q "$work/upstream.git" dev
git -C "$src" cherry-pick -x "$picked" >/dev/null
git -C "$src" push -q -f origin main
bump --rev "$(fork_rev main)" && fail "pinned a main with a cherry-picked upstream commit that adds no fork test"
grep -qF "Upstream adds newer" "$work/out" || fail "did not name the cherry-picked commit"

setup expect
upstream_commit "Upstream adds newer" "$api
pub fn newer() {}" >/dev/null
sync_branch sync
measured="$(fork_rev sync)"
fork_change "A fix lands on main after the measurement"
moved_main="$(fork_rev main)"
bump --branch sync --expect "$measured" && fail "pinned a main other than the measured revision"
grep -qF "is not $measured" "$work/out" || fail "did not say the new main is not the measured revision"
[ "$(fork_rev main)" = "$moved_main" ] || fail "pushed main though it is not the measured revision"
pin_unchanged || fail "moved the pin though the new main is not the measured revision"
git -C "$work/sync-src" pull -q --no-rebase --no-edit origin main
git -C "$work/sync-src" push -q origin sync
measured="$(fork_rev sync)"
bump --branch sync --expect "$measured" || fail "refused the measured revision once the branch holds main"
[ "$(fork_rev main)" = "$measured" ] || fail "did not push the measured revision as main"
[ "$(pinned)" = "$measured" ] || fail "did not pin the measured revision"

setup refit
branch_from_main sync
change "$work/sync-src" "Untested fix before the merge" untested
git -C "$work/sync-src" push -q origin sync
upstream_commit "Upstream renames nothing yet" "$api
pub fn newer() {}" >/dev/null
git -C "$work/sync-src" pull -q --no-rebase --no-edit "$work/upstream.git" dev
change "$work/sync-src" "Refit the fork to the merge" untested
git -C "$work/sync-src" push -q origin sync
bump --branch sync && fail "merged a commit before the sync's merge that adds no fork test"
grep -qE "^  [0-9a-f]+ Untested fix before the merge" "$work/out" || fail "did not name the commit before the merge"
grep -qE "^  [0-9a-f]+ Refit the fork to the merge" "$work/out" && fail "asked a refit after a merge of upstream's dev for a fork test"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though a commit before the merge adds no fork test"

setup patch-section
mkdir -p "$work/upstream-src/vendor/wgpu-hal/src"
printf '[package]\nname = "wgpu-hal"\nversion = "0.1.0"\nedition = "2021"\n' >"$work/upstream-src/vendor/wgpu-hal/Cargo.toml"
: >"$work/upstream-src/vendor/wgpu-hal/src/lib.rs"
upstream_commit "Upstream patches another crate" "" 'wgpu-hal = { path = "vendor/wgpu-hal" }' >/dev/null
sync_branch sync
bump --branch sync && fail "moved the pin though Rune's [patch.crates-io] changed"
grep -qE "Rune's \[patch.crates-io\] at [0-9a-f]{40} differs from native/Cargo.toml's" "$work/out" || fail "did not say Rune's [patch.crates-io] changed"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though native/Cargo.toml lacks Rune's new [patch.crates-io]"
grep -qF "< wgpu-hal" "$work/out" || fail "did not show the [patch.crates-io] difference"
pin_unchanged || fail "moved the pin though Rune's [patch.crates-io] changed"
printf 'wgpu-hal = { git = "file://%s", rev = "%s" }\n' "$work/fork.git" "$old_main" >>"$work/attn/native/Cargo.toml"
commit "$work/attn" "Repeat Rune's new patch"
bump --branch sync || fail "the sync failed after native/Cargo.toml repeated Rune's new [patch.crates-io]"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin once native/Cargo.toml repeated Rune's new [patch.crates-io]"

setup conflict
upstream_commit "Upstream rewrites the api" 'pub fn answer() -> u32 { 42 }
pub fn greeting() -> &'"'"'static str { "hello" }' >/dev/null
sync_branch sync
printf '%s\n' "$api" 'pub fn patched() {}' >"$work/patch/crates/rune/src/api.rs"
echo "// the api is patched" >>"$work/patch/crates/rune/src/fork_tests.rs"
commit "$work/patch" "Patch the api"
git -C "$work/patch" push -q origin main
old_main="$(fork_rev main)"
bump --branch sync && fail "reported success though the sync conflicts with main"
grep -qF "conflicts in: crates/rune/src/api.rs" "$work/out" || fail "did not name the conflicting file"
grep -qF "bring sync up to main" "$work/out" || fail "did not say how to take a branch that conflicts"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though the sync conflicts"
pin_unchanged || fail "moved the pin though the sync conflicts"
[ -z "$(git -C "$work/clone" worktree list | sed 1d)" ] || fail "left its worktree in the Rune clone"

setup refusals
bump && fail "ran without a mode"
grep -qF "usage: scripts/rune-bump --branch" "$work/out" || fail "did not show the usage without a mode"
bump --pick "$old_main" && fail "took --pick, which merging upstream replaced"
grep -qF "usage: scripts/rune-bump --branch" "$work/out" || fail "did not show the usage for --pick"
echo "# edit" >>"$work/attn/native/Cargo.toml"
bump --rev "$old_main" && fail "moved the pin over uncommitted changes to native/Cargo.toml"
grep -qF "uncommitted changes" "$work/out" || fail "did not say native/ has uncommitted changes"
git -C "$work/attn" checkout -q -- native

setup stale-checkout
fork_change "Fix on main"
git clone -q "$work/attn.git" "$work/attn-elsewhere"
echo "# landed elsewhere" >>"$work/attn-elsewhere/Makefile"
commit "$work/attn-elsewhere" "Another landing"
git -C "$work/attn-elsewhere" push -q origin main
bump --rev "$(fork_rev main)" && fail "ran in a checkout that lacks attn's origin/main"
grep -qF "this checkout lacks attn's origin/main" "$work/out" || fail "did not say the checkout lacks attn's origin/main"
grep -qF "fetch upstream dev and the fork" "$work/out" && fail "started the bump before refusing a checkout that lacks origin/main"
pin_unchanged || fail "moved the pin in a checkout that lacks attn's origin/main"
git -C "$work/attn" pull -q --rebase origin main
bump --rev "$(fork_rev main)" || fail "refused a checkout rebased onto attn's origin/main"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin once the checkout holds attn's origin/main"

setup native-red
upstream_commit "Upstream drops the greeting" 'pub fn answer() -> u32 { 42 }' >/dev/null
sync_branch sync
bump --branch sync && fail "reported success though the native suite fails"
grep -qE "the native suite fails at [0-9a-f]{40}; the fork's main stays where it was" "$work/out" || fail "did not say the native suite fails at the new rev and main stays"
grep -qF "greeting" "$work/out" || fail "did not show the native suite's failure"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed a main attn's native suite fails against"
[ -z "$(candidates)" ] || fail "left the candidate ref on the fork"

setup breaking-branch
branch_from_main rename
printf '%s\n' 'pub fn answer() -> u32 { 42 }' 'pub fn salutation() -> &'"'"'static str { "hi" }' >"$work/rename-src/crates/rune/src/api.rs"
echo "// the greeting is a salutation" >>"$work/rename-src/crates/rune/src/fork_tests.rs"
commit "$work/rename-src" "Rename the greeting"
git -C "$work/rename-src" push -q origin rename
bump --branch rename && fail "reported success though the branch breaks attn"
grep -qF "the fork's main stays where it was" "$work/out" || fail "did not say main stays when the branch breaks attn"
grep -qF "run scripts/rune-bump --branch rename" "$work/out" || fail "did not say how to bring the branch in once attn is fixed"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed a branch that breaks attn into the fork's main"
[ -z "$(candidates)" ] || fail "left the candidate ref on the fork"
git -C "$work/attn" checkout -q -- native
sed -i.bak 's/rune::greeting()/rune::salutation()/' "$work/attn/native/crates/app/src/lib.rs" && rm "$work/attn/native/crates/app/src/lib.rs.bak"
bump --branch rename || fail "refused the branch once attn uses its new API"
git -C "$work/fork.git" merge-base --is-ancestor rename main || fail "did not bring the branch into main once attn passes"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin the main it pushed"
[ -z "$(candidates)" ] || fail "left the candidate ref on the fork after pushing main"

setup main-moved
branch_from_main topic
change "$work/topic-src" "Topic fix"
git -C "$work/topic-src" push -q origin topic
git clone -q -b main "$work/fork.git" "$work/main-src"
change "$work/main-src" "Another Builder lands meanwhile"
printf 'test-native:\n\tgit -C "%s" push -q origin HEAD:main\n\tcd native && cargo test --workspace --locked\n' "$work/main-src" >"$work/attn/Makefile"
commit "$work/attn" "A native suite during which main moves"
moved="$(git -C "$work/main-src" rev-parse HEAD)"
bump --branch topic && fail "reported success though main moved during the native suite"
grep -qF "the fork's main moved while the native suite ran" "$work/out" || fail "did not say main moved during the native suite"
[ "$(fork_rev main)" = "$moved" ] || fail "overwrote a main that moved during the native suite"

setup lock
fork_change "Fix on main"
exec 8>>"$work/lock"
flock 8
mkfifo "$work/stream"
(cd "$work/attn" && TMPDIR="$work" RUNE_UPSTREAM="$work/upstream.git" RUNE_FORK="$work/fork.git" RUNE_CLONE="$work/clone" \
  RUNE_LOCK="$work/lock" FAKE_GH="$work/gh" FAKE_MAC="$work/mac" scripts/rune-bump --rev "$(fork_rev main)") >"$work/stream" 2>&1 8>&- &
bumping=$!
exec 7<"$work/stream"
read -r first <&7
exec 8>&-
cat <&7 >"$work/out"
exec 7<&-
wait "$bumping" || fail "--rev failed once the lock was free"
[ "$first" = "rune-bump: waiting for $work/lock, held by another Rune build" ] || fail "did not wait for the lock another Rune build held: $first"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin once the lock was free"

setup lock-outlived
fork_change "Fix on main"
printf 'test-native:\n\tsleep 600 >/dev/null 2>&1 & echo $$! >"%s"\n\tcd native && cargo test --workspace --locked\n' "$work/server.pid" >"$work/attn/Makefile"
commit "$work/attn" "A native suite whose build leaves a server running"
bumped=0 held=0
bump --rev "$(fork_rev main)" || bumped=1
flock -n "$work/lock" true || held=1
kill "$(cat "$work/server.pid")"
[ "$bumped" = 0 ] || fail "--rev failed with a server left running"
[ "$held" = 0 ] || fail "left the lock held by a server its build started"

setup rev
fork_change "Fix on main"
bump --rev "$(fork_rev main)" || fail "--rev failed"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "--rev did not pin the given revision"
[ "$(fork_rev dev)" = "$(git -C "$work/upstream.git" rev-parse dev)" ] || fail "--rev touched the fork's dev"
git -C "$work/main-src" checkout -q -b elsewhere
change "$work/main-src" "Off main"
git -C "$work/main-src" push -q origin elsewhere
git -C "$work/attn" checkout -q -- native
bump --rev "$(fork_rev elsewhere)" && fail "pinned a revision that is not on the fork's main"
grep -qF "is not on the fork's main" "$work/out" || fail "did not say the revision is off main"

setup branch
branch_from_main topic
change "$work/topic-src" "Topic fix" untested
git -C "$work/topic-src" push -q origin topic
bump --branch topic && fail "merged a branch whose commit adds no fork test"
grep -qF "Topic fix" "$work/out" || fail "did not name the branch's commit that adds no fork test"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though the branch's commit adds no fork test"
echo "// Topic fix" >>"$work/topic-src/crates/rune/src/fork_tests.rs"
git -C "$work/topic-src" add -A && git -C "$work/topic-src" commit -q --amend --no-edit
git -C "$work/topic-src" push -q -f origin topic
bump --branch topic || fail "--branch failed"
git -C "$work/fork.git" merge-base --is-ancestor topic main || fail "--branch did not bring the branch into main"
git -C "$work/fork.git" merge-base --is-ancestor "$old_main" main || fail "--branch rewrote main"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "--branch did not pin the new main"
grep -qF "ok fork_tests::the_answer_holds" "$work/out" || fail "--branch did not run the fork's tests"
upstream_commit "Upstream moves on" "$api
pub fn newer() {}" >/dev/null
git -C "$work/topic-src" fetch -q "$work/upstream.git" dev
git -C "$work/topic-src" merge -q --no-edit FETCH_HEAD
git -C "$work/topic-src" push -q origin topic
git -C "$work/attn" checkout -q -- native
bump --branch topic || fail "refused a branch that merged upstream's dev"
git -C "$work/fork.git" merge-base --is-ancestor "$(upstream_dev)" main || fail "did not bring upstream's dev into main"


refused_without_vm() {
  touch "$work/mac/reachable"
  vm_run success success
  refused_on_macos "$1"
  [ ! -f "$work/mac/script" ] || fail "ran the macOS VM though GitHub ran the macOS job, which $1"
}

macos_case linux-red
linux_job "$(ran ubuntu-24.04 1 failure failure success)"
refused_on_macos "the whole suite fails on Linux"
grep -qF "Linux job in https://github.com/SolenesInc/rune/actions/runs/7 ended failure" "$work/out" || fail "did not name the failed Linux run"

macos_case linux-no-runner
linux_job "$(sed 's/macos-15/ubuntu-24.04/g' <<<"$never_ran")"
touch "$work/mac/reachable"
vm_run success success
refused_on_macos "GitHub gave the Linux job no runner"
grep -qF "GitHub gave the Linux job in https://github.com/SolenesInc/rune/actions/runs/7 no runner" "$work/out" || fail "did not say the Linux job had no runner"
[ ! -f "$work/mac/script" ] || fail "ran the macOS VM for a Linux job that had no runner"

macos_case macos-red
macos_job "$(ran macos-15 2 failure success failure)"
printf 'test tests::fork_holds_on_macos ... FAILED\n' >"$work/gh/2/fork.log"
refused_without_vm "failed"
grep -qF "macOS job in https://github.com/SolenesInc/rune/actions/runs/7 ended failure" "$work/out" || fail "did not name the failed macOS run"
grep -qF "fork_holds_on_macos ... FAILED" "$work/out" || fail "did not show the test that failed in the macOS job"

macos_case macos-red-no-log
macos_job "$(ran macos-15 2 failure success failure)"
touch "$work/gh/2/unreadable"
refused_without_vm "failed with a log that cannot be read"
grep -qF "macOS job in https://github.com/SolenesInc/rune/actions/runs/7 ended failure" "$work/out" || fail "did not name the failed macOS run whose log cannot be read"

macos_case macos-green-no-log
touch "$work/gh/2/unreadable"
refused_without_vm "passed with a log that cannot be read"
grep -qF "its log cannot be read" "$work/out" || fail "did not say the macOS job's log cannot be read"

macos_case gui-suite-skipped
printf 'test tests::fork_holds_on_macos ... ok\nfork_launcher_panel_hide: skipped (set RUNE_GUI_TESTS=1 in a GUI session)\n' >"$work/gh/2/fork.log"
refused_on_macos "a fork GUI suite skipped in the macOS job's fork step"
grep -qF "fork_launcher_panel_hide: skipped" "$work/out" || fail "did not name the fork GUI suite that skipped"

macos_case macos-vm
macos_job "$never_ran"
touch "$work/mac/reachable"
vm_run success success
bump --branch sync || fail "the macOS VM route failed"
grep -qF "rune-bump: the whole suite passed on macOS in the macOS VM on Victors-MacBook-Air" "$work/out" || fail "did not take the macOS VM's suite step"
grep -qF "rune-bump: 2 fork tests passed on macOS in the macOS VM on Victors-MacBook-Air" "$work/out" || fail "did not take the macOS VM's fork step"
grep -qF "$(fork_rev main)" "$work/mac/script" || fail "did not run the macOS VM at the candidate"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin after the macOS VM passed"

macos_case macos-vm-suite-red
macos_job "$never_ran"
touch "$work/mac/reachable"
printf 'test tests::an_upstream_test_holds ... FAILED\n' >"$work/gh/2/suite.log"
vm_run failure success
refused_on_macos "a test whose path has no fork_ fails in the macOS VM"
grep -qF "suite step ended failure in the macOS VM" "$work/out" || fail "did not say the macOS VM's suite step failed"
grep -qF "an_upstream_test_holds ... FAILED" "$work/out" || fail "did not name the test that failed in the macOS VM"

macos_case macos-vm-red
macos_job "$never_ran"
touch "$work/mac/reachable"
printf 'test tests::fork_holds_on_macos ... FAILED\n' >"$work/gh/2/fork.log"
vm_run success failure
refused_on_macos "the fork's tests fail in the macOS VM"

macos_case macos-vm-broken
macos_job "$never_ran"
touch "$work/mac/reachable"
vm_run success success
echo 1 >"$work/mac/vm.exit"
refused_on_macos "the macOS VM could not run the steps"

macos_case mac-unreachable
macos_job "$never_ran"
refused_on_macos "the Mac is unreachable"
grep -qF "the Mac Victors-MacBook-Air is unreachable over ssh" "$work/out" || fail "did not say the Mac is unreachable"

macos_case no-mac
macos_job "$never_ran"
touch "$work/mac/reachable"
export RUNE_MAC=
refused_on_macos "no Mac is named"
unset RUNE_MAC
grep -qF "RUNE_MAC is empty" "$work/out" || fail "did not say no Mac is named"

echo "rune-bump tests passed"
