#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
base="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/attn-rune-bump-test.XXXXXX")" && pwd)"
trap 'rm -rf "$base"' EXIT
PATH="$(rustc --print sysroot)/bin:$PATH"
export CARGO_HOME="$base/cargo-home"
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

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
# forked into a main branch that carries one change, listed in FORK.md with its
# tests.
setup() {
  case_name="$1"
  work="$base/$1"
  mkdir -p "$work"
  : >"$work/out"
  local up="$work/upstream-src"
  git init -q -b dev "$up"
  printf '[workspace]\nmembers = ["crates/*"]\nexclude = ["vendor"]\nresolver = "2"\n\n[patch.crates-io]\nwinit = { path = "vendor/winit" }\n' >"$up/Cargo.toml"
  write_crate "$up" rune 'mod api;
pub use api::*;'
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
  cat >>"$patch/crates/rune/src/lib.rs" <<'EOF'
#[cfg(test)]
mod tests {
    #[test]
    fn the_answer_holds() { assert_eq!(super::answer(), 42); }
    #[test]
    #[should_panic(expected = "never 41")]
    fn a_wrong_answer_panics() { assert!(super::answer() != 42, "never 41"); }
    #[cfg(target_os = "macos")]
    #[test]
    fn only_on_macos() {}
    #[cfg(target_os = "linux")]
    #[test]
    fn only_on_linux() {}
}
EOF
  cat >>"$patch/crates/rune-kit/src/lib.rs" <<'EOF'
#[cfg(test)]
mod tests {
    #[test]
    fn the_kit_holds() { assert_eq!(super::kit(), 1); }
    #[cfg(feature = "mermaid")]
    #[test]
    fn a_diagram_draws() {}
}
EOF
  cat >>"$patch/crates/rune-mermaid/src/lib.rs" <<'EOF'
#[cfg(test)]
mod tests {
    #[test]
    fn the_shapes_hold() { assert_eq!(super::shapes(), 3); }
}
EOF
  cat >"$patch/FORK.md" <<'EOF'
# The fork

## Our changes

| Change | Why it is in Rune | Test |
|---|---|---|
| The answer stays 42 (`rune/src/lib.rs`) | The answer is Rune's | `tests::the_answer_holds`, `tests::a_wrong_answer_panics` |
| The kit holds | Inside `Kit \| Menu` | `tests::the_kit_holds` (rune-kit), `tests::only_on_macos` (macOS), `tests::only_on_linux` (Linux), `tests::a_diagram_draws` (rune-kit) |
| The shapes hold | Inside the diagram parser | `tests::the_shapes_hold` (rune-mermaid) |

## Not carried over

Nothing yet.
EOF
  printf 'FORK.md merge=union\n' >"$patch/.gitattributes"
  mkdir -p "$patch/scripts"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >>"$TMPDIR/through-test-sh"\nexec cargo test "$@"\n' >"$patch/scripts/test.sh"
  chmod +x "$patch/scripts/test.sh"
  commit "$patch" "Patch the answer"
  git -C "$patch" push -q origin main
  old_main="$(git -C "$patch" rev-parse HEAD)"

  git clone -q "$work/fork.git" "$work/clone"

  mkdir -p "$work/bin"
  cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$GH_CALLS"
case "$*" in
  "workflow run "*) echo "https://github.com/test/rune/actions/runs/7" ;;
  "run view "*" --json jobs "*) echo "11 ${GH_JOB_CONCLUSION:-success}" ;;
  "run view "*" --job 11 --log")
    [ "${GH_JOB_CONCLUSION:-success}" != cancelled ] || { echo "log not found: 11" >&2; exit 1; }
    [ ! -f "$GH_LOG" ] || cat "$GH_LOG"
    ;;
esac
EOF
  chmod +x "$work/bin/gh"
  fork_tests_logs "test tests::$(off_host_test) ... ok"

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
}

upstream_commit() {
  local up="$work/upstream-src"
  [ -z "${2-}" ] || printf '%s\n' "$2" >"$up/crates/rune/src/api.rs"
  [ -z "${3-}" ] || printf '%s\n' "$3" >>"$up/Cargo.toml"
  commit "$up" "$1"
  git -C "$up" push -q "$work/upstream.git" dev
}

bump() {
  (cd "$work/attn" && TMPDIR="$work" RUNE_UPSTREAM="$work/upstream.git" RUNE_FORK="$work/fork.git" RUNE_CLONE="$work/clone" \
    RUNE_FORK_REPO=test/rune GH_CALLS="$work/gh-calls" GH_LOG="$work/fork-tests.log" PATH="$work/bin:$PATH" \
    scripts/rune-bump "$@") >"$work/out" 2>&1
}

fork_rev() { git -C "$work/fork.git" rev-parse "$1"; }
pinned() { grep -oE 'rev = "[0-9a-f]{40}"' "$work/attn/native/Cargo.toml" | cut -d'"' -f2 | sort -u; }
pin_unchanged() { git -C "$work/attn" diff --quiet; }

upstream_commit() {
  local up="$work/upstream-src"
  [ -z "${2-}" ] || printf '%s\n' "$2" >"$up/crates/rune/src/api.rs"
  [ -z "${3-}" ] || printf '%s\n' "$3" >>"$up/Cargo.toml"
  commit "$up" "$1"
  git -C "$up" push -q "$work/upstream.git" dev
  git -C "$up" rev-parse HEAD
}

# Records a commit by its hash in FORK.md's "Our changes".
list_commit() {
  COMMIT="$2" perl -0pi -e 's/\n## Not carried over/\nRecorded by hash: `$ENV{COMMIT}`.\n\n## Not carried over/' "$1/FORK.md"
  grep -qF "\`$2\`." "$1/FORK.md" || { echo "list_commit could not list $2" >&2; exit 1; }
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

# Commits a change to the fork's main through a clone of it. Unless told not
# to, the same commit extends the first row of FORK.md's "Our changes".
fork_change() {
  local src="$work/main-src"
  [ -d "$src" ] || git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" pull -q --ff-only
  echo "// $1" >>"$src/crates/rune/src/lib.rs"
  if [ "${2-}" != unlisted ]; then
    sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and $1/" "$src/FORK.md" && rm "$src/FORK.md.bak"
  fi
  commit "$src" "$1"
  git -C "$src" push -q origin main
}

bump() {
  (cd "$work/attn" && TMPDIR="$work" RUNE_UPSTREAM="$work/upstream.git" RUNE_FORK="$work/fork.git" RUNE_CLONE="$work/clone" \
    RUNE_FORK_REPO=test/rune GH_CALLS="$work/gh-calls" GH_LOG="$work/fork-tests.log" PATH="$work/bin:$PATH" \
    scripts/rune-bump "$@") >"$work/out" 2>&1
}

fork_rev() { git -C "$work/fork.git" rev-parse "$1"; }
fork_md() { git -C "$work/fork.git" show main:FORK.md; }

# Writes what the fork's tests workflow logs, as gh run view --job --log prints it, for its job on
# the platform that is not this host.
fork_tests_logs() {
  local job="test (macos-latest)" line
  [ "$(uname -s)" != Darwin ] || job="test (ubuntu-24.04)"
  : >"$work/fork-tests.log"
  for line in "$@"; do
    printf '%s\tRun scripts/test.sh\t2026-12-04T10:00:00.0000000Z %s\n' "$job" "$line" >>"$work/fork-tests.log"
  done
}
elsewhere() { if [ "$(uname -s)" = Darwin ]; then echo Linux; else echo macOS; fi; }
off_host_test() { if [ "$(uname -s)" = Darwin ]; then echo only_on_linux; else echo only_on_macos; fi; }
pinned() { grep -oE 'rev = "[0-9a-f]{40}"' "$work/attn/native/Cargo.toml" | cut -d'"' -f2 | sort -u; }
pin_unchanged() { git -C "$work/attn" diff --quiet; }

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
grep -qF "ok tests::the_answer_holds" "$work/out" || fail "did not run the tests FORK.md lists"
[ -f "$work/through-test-sh" ] || fail "ran the fork's tests without its scripts/test.sh"
grep -qF "ok tests::the_kit_holds" "$work/out" || fail "did not run every test of a row FORK.md lists"
grep -qF "ok tests::a_wrong_answer_panics" "$work/out" || fail "missed a should_panic test FORK.md lists"
grep -qF "ok tests::the_shapes_hold" "$work/out" || fail "missed a rune-mermaid test FORK.md lists"
if [ "$(uname -s)" = Darwin ]; then
  grep -qxF "rune-bump:   ok tests::only_on_macos" "$work/out" || fail "skipped a macOS test on macOS"
else
  grep -qxF "rune-bump:   ok tests::only_on_linux" "$work/out" || fail "skipped a Linux test on Linux"
fi
grep -q -- "$(off_host_test)" "$work/through-test-sh" && fail "ran a test FORK.md lists for $(elsewhere) on this host"
grep -qxF "workflow run fork-tests.yml -R test/rune --ref rune-bump/$(fork_rev main) -f gui_suites=" "$work/gh-calls" || fail "did not run the fork's tests on the new main for its $(elsewhere) test"
grep -qxF "rune-bump:   ok tests::$(off_host_test) on $(elsewhere)" "$work/out" || fail "did not take the $(elsewhere) test's pass from the fork's tests"

grep -qE "test result: ok. 1 passed" "$work/out" || fail "did not show the native suite's result"

setup elsewhere-fails
fork_tests_logs "test tests::$(off_host_test) ... FAILED"
upstream_commit "Upstream moves on" "$api
pub fn newer() {}" >/dev/null
sync_branch sync
bump --branch sync && fail "moved main though the fork's tests did not pass the test FORK.md lists for $(elsewhere)"
grep -qF "did not pass on their platform in https://github.com/test/rune/actions/runs/7: tests::$(off_host_test)" "$work/out" || fail "did not name the $(elsewhere) test the fork's tests did not pass"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though the fork's tests failed a test FORK.md lists"
pin_unchanged || fail "kept the pin move though the fork's tests failed a test FORK.md lists"
fork_tests_logs "test tests::$(off_host_test) ... ok"
GH_JOB_CONCLUSION=cancelled bump --branch sync && fail "moved main though the fork's tests' $(elsewhere) job never ran"
grep -qF "the fork's tests' $(elsewhere) job in https://github.com/test/rune/actions/runs/7 ended cancelled with no log" "$work/out" || fail "did not say the fork's tests' $(elsewhere) job ended without a log"
grep -qF "run scripts/rune-bump --branch sync" "$work/out" || fail "did not say how to try again once GitHub has a runner"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though the fork's tests' $(elsewhere) job never ran"

setup broken-sync
upstream_commit "Upstream changes the answer" 'pub fn answer() -> u32 { 41 }
pub fn greeting() -> &'"'"'static str { "hi" }' >/dev/null
sync_branch sync
bump --branch sync && fail "landed a sync that fails a listed test"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed a main whose listed tests fail"
pin_unchanged || fail "moved the pin after the fork's tests failed"
grep -qF "run the tests FORK.md lists failed" "$work/out" || fail "did not name the step that failed"
grep -qF "assertion" "$work/out" || fail "did not show the failing test's output"

setup stale-ledger
sed -i.bak 's/tests::the_kit_holds/tests::renamed_away/' "$work/patch/FORK.md" && rm "$work/patch/FORK.md.bak"
commit "$work/patch" "Name a test that does not exist"
git -C "$work/patch" push -q origin main
old_main="$(fork_rev main)"
upstream_commit "Upstream moves on" "$api
pub fn newer() {}" >/dev/null
sync_branch sync
bump --branch sync && fail "accepted a FORK.md that names a test that does not run"
grep -qF "tests::renamed_away" "$work/out" || fail "did not name the test FORK.md lists but did not run"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though a listed test did not run"

setup untested-row
printf '| A change with no test | Inside Rune | |\n' >"$work/patch/row"
sed -i.bak '/^| The shapes hold/r '"$work/patch/row" "$work/patch/FORK.md" && rm "$work/patch/FORK.md.bak" "$work/patch/row"
commit "$work/patch" "Add a row that names no test"
git -C "$work/patch" push -q origin main
old_main="$(fork_rev main)"
upstream_commit "Upstream moves on" "$api
pub fn newer() {}" >/dev/null
sync_branch sync
bump --branch sync && fail "accepted a FORK.md row that names no test"
grep -qF "A change with no test" "$work/out" || fail "did not name the row that names no test"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though a row names no test"

setup unlisted
fork_change "Listed fix"
git -C "$work/main-src" checkout -q -b side
echo "// side" >>"$work/main-src/crates/rune/src/lib.rs"
commit "$work/main-src" "Side fix"
git -C "$work/main-src" checkout -q main
git -C "$work/main-src" cherry-pick -x side >/dev/null
list_commit "$work/main-src" "$(git -C "$work/main-src" rev-parse --short=8 HEAD)"
commit "$work/main-src" "List the side fix"
git -C "$work/main-src" push -q origin main
bump --rev "$(fork_rev main)" || fail "refused a main whose commits FORK.md lists, one of them picked from a fork branch"
git -C "$work/attn" checkout -q -- native
fork_change "Unlisted fix" unlisted
bump --rev "$(fork_rev main)" && fail "pinned a main with a commit FORK.md does not list"
grep -qF "records none of these commits" "$work/out" || fail "did not say FORK.md does not record a commit"
grep -qF "Unlisted fix" "$work/out" || fail "did not name the commit FORK.md lacks"
grep -qF "Listed fix" "$work/out" && fail "named a commit FORK.md lists"
pin_unchanged || fail "moved the pin though FORK.md lacks a row"
git -C "$work/main-src" reset -q --hard HEAD^
picked="$(upstream_commit "Upstream adds newer" "$api
pub fn newer() {}")"
git -C "$work/main-src" fetch -q "$work/upstream.git" dev
git -C "$work/main-src" cherry-pick -x "$picked" >/dev/null
git -C "$work/main-src" push -q -f origin main
bump --rev "$(fork_rev main)" && fail "pinned a main with a cherry-picked upstream commit FORK.md does not record"
grep -qF "Upstream adds newer" "$work/out" || fail "did not name the cherry-picked commit FORK.md lacks"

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
sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and the api is patched/" "$work/patch/FORK.md" && rm "$work/patch/FORK.md.bak"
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

candidates() { git -C "$work/fork.git" for-each-ref --format='%(refname)' refs/heads/rune-bump; }

setup native-red
upstream_commit "Upstream drops the greeting" 'pub fn answer() -> u32 { 42 }' >/dev/null
sync_branch sync
bump --branch sync && fail "reported success though the native suite fails"
grep -qE "the native suite fails at [0-9a-f]{40}; the fork's main stays where it was" "$work/out" || fail "did not say the native suite fails at the new rev and main stays"
grep -qF "greeting" "$work/out" || fail "did not show the native suite's failure"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed a main attn's native suite fails against"
[ -z "$(candidates)" ] || fail "left the candidate ref on the fork"

setup breaking-branch
git clone -q -b main "$work/fork.git" "$work/branch-src"
git -C "$work/branch-src" checkout -q -b rename
printf '%s\n' 'pub fn answer() -> u32 { 42 }' 'pub fn salutation() -> &'"'"'static str { "hi" }' >"$work/branch-src/crates/rune/src/api.rs"
sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and the greeting is a salutation/" "$work/branch-src/FORK.md" && rm "$work/branch-src/FORK.md.bak"
commit "$work/branch-src" "Rename the greeting"
git -C "$work/branch-src" push -q origin rename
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
git clone -q -b main "$work/fork.git" "$work/branch-src"
git -C "$work/branch-src" checkout -q -b topic
sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and topic/" "$work/branch-src/FORK.md" && rm "$work/branch-src/FORK.md.bak"
commit "$work/branch-src" "Topic fix"
git -C "$work/branch-src" push -q origin topic
git clone -q -b main "$work/fork.git" "$work/main-src"
sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and meanwhile/" "$work/main-src/FORK.md" && rm "$work/main-src/FORK.md.bak"
commit "$work/main-src" "Another Builder lands meanwhile"
printf 'test-native:\n\tgit -C "%s" push -q origin HEAD:main\n\tcd native && cargo test --workspace --locked\n' "$work/main-src" >"$work/attn/Makefile"
commit "$work/attn" "A native suite during which main moves"
moved="$(git -C "$work/main-src" rev-parse HEAD)"
bump --branch topic && fail "reported success though main moved during the native suite"
grep -qF "the fork's main moved while the native suite ran" "$work/out" || fail "did not say main moved during the native suite"
[ "$(fork_rev main)" = "$moved" ] || fail "overwrote a main that moved during the native suite"

setup rev
fork_change "Fix on main"
bump --rev "$(fork_rev main)" || fail "--rev failed"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "--rev did not pin the given revision"
[ "$(fork_rev dev)" = "$(git -C "$work/upstream.git" rev-parse dev)" ] || fail "--rev touched the fork's dev"
git -C "$work/main-src" checkout -q -b elsewhere
echo "// elsewhere" >>"$work/main-src/crates/rune/src/lib.rs"
commit "$work/main-src" "Off main"
git -C "$work/main-src" push -q origin elsewhere
git -C "$work/attn" checkout -q -- native
bump --rev "$(fork_rev elsewhere)" && fail "pinned a revision that is not on the fork's main"
grep -qF "is not on the fork's main" "$work/out" || fail "did not say the revision is off main"

setup branch
git clone -q -b main "$work/fork.git" "$work/branch-src"
git -C "$work/branch-src" checkout -q -b topic
echo "// topic" >>"$work/branch-src/crates/rune/src/lib.rs"
commit "$work/branch-src" "Topic fix"
git -C "$work/branch-src" push -q origin topic
bump --branch topic && fail "merged a branch whose commit FORK.md does not list"
grep -qF "Topic fix" "$work/out" || fail "did not name the branch's unlisted commit"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though the branch's commit has no row"
list_commit "$work/branch-src" "$(git -C "$work/branch-src" rev-parse --short=8 HEAD)"
commit "$work/branch-src" "List the topic fix"
git -C "$work/branch-src" push -q origin topic
bump --branch topic || fail "--branch failed"
git -C "$work/fork.git" merge-base --is-ancestor topic main || fail "--branch did not bring the branch into main"
git -C "$work/fork.git" merge-base --is-ancestor "$old_main" main || fail "--branch rewrote main"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "--branch did not pin the new main"
grep -qF "ok tests::the_answer_holds" "$work/out" || fail "--branch did not run the listed tests"
upstream_commit "Upstream moves on" "$api
pub fn newer() {}" >/dev/null
git -C "$work/branch-src" fetch -q "$work/upstream.git" dev
git -C "$work/branch-src" merge -q --no-edit FETCH_HEAD
git -C "$work/branch-src" push -q origin topic
git -C "$work/attn" checkout -q -- native
bump --branch topic || fail "refused a branch that merged upstream's dev"
git -C "$work/fork.git" merge-base --is-ancestor "$(upstream_dev)" main || fail "did not bring upstream's dev into main"

setup integration
src="$work/integration-src"
git clone -q -b main "$work/fork.git" "$src"
git -C "$src" checkout -q -b outside
mkdir -p "$src/crates/rune/tests" "$src/crates/rune-kit/tests/kit_from_outside" "$src/crates/rune-kit/tests/kit"
printf '#[test]\nfn the_answer_holds_from_outside() { assert_eq!(rune::answer(), 42); }\n#[test]\nfn the_greeting_holds_from_outside() { assert_eq!(rune::greeting(), "hi"); }\n' >"$src/crates/rune/tests/outside.rs"
printf '#[cfg(feature = "mermaid")]\n#[test]\nfn a_diagram_draws_from_outside() { assert_eq!(rune_kit::kit(), 1); }\n' >"$src/crates/rune-kit/tests/kit_from_outside/main.rs"
printf 'mod labels;\nmod menus;\n' >"$src/crates/rune-kit/tests/kit/main.rs"
printf '#[test]\nfn a_menu_opens() { assert_eq!(rune_kit::kit(), 1); }\n#[test]\nfn a_menu_never_runs() { panic!("ran a test FORK.md does not name"); }\n' >"$src/crates/rune-kit/tests/kit/menus.rs"
printf '#[test]\nfn a_label_reads() { assert_eq!(rune_kit::kit(), 1); }\n' >"$src/crates/rune-kit/tests/kit/labels.rs"
cat >>"$src/FORK.md.row" <<'EOF2'
| Rune answers apps from outside | The answer is Rune's | `crates/rune/tests/outside.rs::the_answer_holds_from_outside`, `crates/rune-kit/tests/kit_from_outside/main.rs`, `crates/rune-kit/tests/kit/menus.rs::a_menu_opens`, `crates/rune-kit/tests/kit/labels.rs`, `tests` (rune-mermaid) |
EOF2
sed -i.bak '/^| The shapes hold/r '"$src/FORK.md.row" "$src/FORK.md" && rm "$src/FORK.md.bak" "$src/FORK.md.row"
commit "$src" "Test Rune from outside"
git -C "$src" push -q origin outside
bump --branch outside || fail "refused integration tests FORK.md names"
grep -qF "ok crates/rune/tests/outside.rs::the_answer_holds_from_outside" "$work/out" || fail "did not run an integration test FORK.md names"
grep -qF "ok crates/rune-kit/tests/kit_from_outside/main.rs" "$work/out" || fail "did not run an integration test file FORK.md names"
grep -qF "ok tests::the_answer_holds" "$work/out" || fail "skipped the unit tests beside an integration test"
grep -qF "ok crates/rune-kit/tests/kit/menus.rs::a_menu_opens" "$work/out" || fail "did not run a test of an integration module FORK.md names"
grep -qF "ok crates/rune-kit/tests/kit/labels.rs" "$work/out" || fail "did not run an integration module FORK.md names whole"
grep -qxF "rune-bump:   ok tests" "$work/out" || fail "did not run a unit module FORK.md names whole"
[ "$(grep -c -- "--test kit " "$work/through-test-sh")" -eq 1 ] || fail "built an integration target once per test FORK.md names in it"
[ "$(grep -c -- "-p rune --lib" "$work/through-test-sh")" -eq 1 ] || fail "built a crate's lib once per test FORK.md names in it"
[ "$(pinned)" = "$(fork_rev main)" ] || fail "did not pin a main whose integration tests pass"
git -C "$work/attn" checkout -q -- native
sed -i.bak 's/outside.rs::the_answer_holds_from_outside/outside.rs::renamed_away/; s/kit_from_outside\/main.rs/gone.rs/; s/menus.rs::a_menu_opens/menus.rs::a_menu_closes/' "$src/FORK.md" && rm "$src/FORK.md.bak"
commit "$src" "Name integration tests that do not exist"
git -C "$src" push -q origin outside
old_main="$(fork_rev main)"
bump --branch outside && fail "accepted integration tests FORK.md names that do not run"
grep -qF "crates/rune/tests/outside.rs::renamed_away" "$work/out" || fail "did not name the integration test that did not run"
grep -qF "crates/rune-kit/tests/gone.rs" "$work/out" || fail "did not name the integration test file that does not exist"
grep -qF "crates/rune-kit/tests/kit/menus.rs::a_menu_closes" "$work/out" || fail "did not name the integration module's test that did not run"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though a listed integration test did not run"

setup parallel-rows
for branch in left right; do
  src="$work/$branch-src"
  git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" checkout -q -b "$branch"
  echo "// $branch" >>"$src/crates/rune-mermaid/src/$branch.rs"
  printf '| The %s change | Inside Rune | `tests::the_shapes_hold` (rune-mermaid) |\n' "$branch" >"$src/row"
  sed -i.bak '/^| The shapes hold/r '"$src/row" "$src/FORK.md" && rm "$src/FORK.md.bak" "$src/row"
  commit "$src" "The $branch change"
  git -C "$src" push -q origin "$branch"
done
bump --branch left || fail "--branch failed for the first of two branches that each add a FORK.md row"
git -C "$work/attn" checkout -q -- native
bump --branch right || fail "the second of two branches that each add a FORK.md row did not merge"
fork_md | grep -qF "| The left change |" || fail "lost the first branch's FORK.md row"
fork_md | grep -qF "| The right change |" || fail "lost the second branch's FORK.md row"
git -C "$work/fork.git" merge-base --is-ancestor right main || fail "did not bring the second branch into main"

setup parallel-edits
for branch in left right; do
  src="$work/$branch-src"
  git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" checkout -q -b "$branch"
  echo "// $branch" >>"$src/crates/rune-mermaid/src/$branch.rs"
  sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and $branch/; s/^Nothing yet./Not carried over: $branch./" "$src/FORK.md" && rm "$src/FORK.md.bak"
  commit "$src" "The $branch change"
  git -C "$src" push -q origin "$branch"
done
bump --branch left || fail "--branch failed for the first of two branches that extend one FORK.md row"
git -C "$work/attn" checkout -q -- native
old_main="$(fork_rev main)"
bump --branch right && fail "merged a second branch that extends the same FORK.md row, leaving the row twice"
grep -qF "| The answer stays 42, and left (" "$work/out" || fail "did not name main's version of the row both branches extended"
grep -qF "| The answer stays 42, and right (" "$work/out" || fail "did not name the branch's version of the row both branches extended"
grep -qF "Not carried over: right." "$work/out" || fail "did not name a line outside the table both branches changed"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main with a FORK.md row twice"
pin_unchanged || fail "moved the pin though FORK.md has a row twice"
src="$work/right-src"
git -C "$src" pull -q --no-rebase --no-edit origin main 2>/dev/null
grep -qF "| The answer stays 42, and right (" "$src/FORK.md" || fail "the union merge of main into the branch lost a row"
sed -i.bak '/^| The answer stays 42, and left (/d; s/^| The answer stays 42, and right/| The answer stays 42, and left, and right/; /^Not carried over: left./d' "$src/FORK.md" && rm "$src/FORK.md.bak"
commit "$src" "Make the doubled FORK.md lines one"
git -C "$src" push -q origin right
bump --branch right || fail "refused a branch whose later commit made the doubled FORK.md lines one"

setup same-deletion
for branch in left right; do
  src="$work/$branch-src"
  git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" checkout -q -b "$branch"
  echo "// $branch" >>"$src/crates/rune-mermaid/src/$branch.rs"
  sed -i.bak '/^| The shapes hold/d' "$src/FORK.md" && rm "$src/FORK.md.bak"
  commit "$src" "The $branch change drops the shapes row"
  git -C "$src" push -q origin "$branch"
done
bump --branch left || fail "--branch failed for the first of two branches that drop one FORK.md row"
git -C "$work/attn" checkout -q -- native
bump --branch right || fail "refused a second branch that drops the same FORK.md row"

setup adjacent-rows
git clone -q -b main "$work/fork.git" "$work/branch-src"
git -C "$work/branch-src" checkout -q -b topic
echo "// topic" >>"$work/branch-src/crates/rune-mermaid/src/topic.rs"
sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and topic/" "$work/branch-src/FORK.md" && rm "$work/branch-src/FORK.md.bak"
commit "$work/branch-src" "Topic fix"
git clone -q -b main "$work/fork.git" "$work/main-src"
echo "// beside" >>"$work/main-src/crates/rune-mermaid/src/beside.rs"
printf '| The beside change | Inside Rune | `tests::the_shapes_hold` (rune-mermaid) |\n' >"$work/main-src/row"
sed -i.bak '/^| The answer stays 42/r '"$work/main-src/row" "$work/main-src/FORK.md" && rm "$work/main-src/FORK.md.bak" "$work/main-src/row"
commit "$work/main-src" "Another Builder adds the row beside it"
git -C "$work/main-src" push -q origin main
git -C "$work/branch-src" pull -q --no-rebase --no-edit origin main 2>/dev/null
git -C "$work/branch-src" push -q origin topic
old_main="$(fork_rev main)"
bump --branch topic && fail "merged a branch whose FORK.md keeps the row it extended and the old row"
grep -qF "| The answer stays 42, and topic (" "$work/out" || fail "did not name the branch's version of the row it extended"
grep -qF "| The answer stays 42 (" "$work/out" || fail "did not name the old version of the row the union merge kept"
grep -qF "| The beside change |" "$work/out" && fail "named the row main added beside the extended one"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main with a FORK.md row twice"
sed -i.bak '/^| The answer stays 42 (/d' "$work/branch-src/FORK.md" && rm "$work/branch-src/FORK.md.bak"
commit "$work/branch-src" "Drop the old version of the row"
git -C "$work/branch-src" push -q origin topic
git -C "$work/attn" checkout -q -- native
bump --branch topic || fail "refused a branch that extends a FORK.md row beside one main added"
fork_md | grep -qF "| The beside change |" || fail "lost the row main added"

setup same-extension
for branch in left right; do
  src="$work/$branch-src"
  git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" checkout -q -b "$branch"
  echo "// $branch" >>"$src/crates/rune-mermaid/src/$branch.rs"
  sed -i.bak "s/^| The answer stays 42/| The answer stays 42, and shared/" "$src/FORK.md" && rm "$src/FORK.md.bak"
done
printf '| The right change | Inside Rune | `tests::the_shapes_hold` (rune-mermaid) |\n' >"$work/right-src/row"
sed -i.bak '/^| The answer stays 42/r '"$work/right-src/row" "$work/right-src/FORK.md" && rm "$work/right-src/FORK.md.bak" "$work/right-src/row"
for branch in left right; do
  commit "$work/$branch-src" "The $branch change"
  git -C "$work/$branch-src" push -q origin "$branch"
done
bump --branch left || fail "--branch failed for the first of two branches that extend one FORK.md row alike"
git -C "$work/attn" checkout -q -- native
bump --branch right || fail "refused a branch that extends a FORK.md row as main did and adds a row beside it"

# The rebuild's adoption: a merge whose tree is a branch rebuilt on upstream's dev with a ledger
# of its own, over a main whose older commits only the old ledger recorded by hash.
setup adoption
fork_change "Recorded by hash" unlisted
list_commit "$work/main-src" "$(git -C "$work/main-src" rev-parse --short=8 HEAD)"
commit "$work/main-src" "Record it by hash"
git -C "$work/main-src" push -q origin main
upstream_commit "Upstream moves on" "$api
pub fn newer() {}" >/dev/null
rebuild="$work/rebuild-src"
git clone -q -b dev "$work/upstream.git" "$rebuild"
mkdir -p "$rebuild/scripts"
git -C "$work/main-src" show HEAD:scripts/test.sh >"$rebuild/scripts/test.sh"
chmod +x "$rebuild/scripts/test.sh"
printf 'FORK.md merge=union\n' >"$rebuild/.gitattributes"
git -C "$work/main-src" show HEAD:crates/rune-mermaid/src/lib.rs >"$rebuild/crates/rune-mermaid/src/lib.rs"
printf '#[cfg(test)]\nmod rebuilt {\n    #[test]\n    fn the_rebuild_holds() { assert_eq!(super::answer(), 42); }\n}\n' >>"$rebuild/crates/rune/src/lib.rs"
cat >"$rebuild/FORK.md" <<'EOF'
# The fork

## Our changes

| Change | Why it is in Rune | Test |
|---|---|---|
| The shapes hold | Inside the diagram parser | `tests::the_shapes_hold` (rune-mermaid) |
| The answer stays 42 on upstream's dev | The answer is Rune's | `rebuilt::the_rebuild_holds` |

## Not carried over

The old ledger.
EOF
commit "$rebuild" "Rebuild the answer on upstream's dev"
git -C "$rebuild" push -q "$work/fork.git" HEAD:refs/heads/rebuild
git -C "$rebuild" fetch -q "$work/fork.git" main
adoption="$(git -C "$rebuild" commit-tree "HEAD^{tree}" -p FETCH_HEAD -p HEAD -m "Rebuild main on upstream dev")"
git -C "$rebuild" push -q "$work/fork.git" "$adoption:refs/heads/adoption"
bump --branch adoption || fail "refused the rebuild's adoption"
[ "$(fork_rev main)" = "$adoption" ] || fail "did not fast-forward main to the adoption"
[ "$(pinned)" = "$adoption" ] || fail "did not pin the adoption"
grep -qF "ok rebuilt::the_rebuild_holds" "$work/out" || fail "did not run the rebuilt ledger's tests"
grep -qF "the_answer_holds" "$work/out" && fail "ran a test only the old ledger names"

# A suite of a harness = false target, such as Rune's macOS GUI suites, prints its own verdict.
setup harness-suite
src="$work/branch-src"
git clone -q -b main "$work/fork.git" "$src"
git -C "$src" checkout -q -b panel
mkdir -p "$src/crates/rune/tests/harness"
printf '\n[[test]]\nname = "harness"\nharness = false\n' >>"$src/crates/rune/Cargo.toml"
cat >"$src/crates/rune/tests/harness/main.rs" <<'EOF'
mod panel;
fn main() {
    if std::env::var_os("PANEL_SHOWS").is_none() {
        println!("panel: skipped (set PANEL_SHOWS=1 where windows show)");
        return;
    }
    panel::run();
    println!("panel: ok");
}
EOF
printf 'pub fn run() { assert_eq!(rune::answer(), 42); }\n' >"$src/crates/rune/tests/harness/panel.rs"
printf '| A panel shows | Inside Rune | `crates/rune/tests/harness/panel.rs` |\n' >"$src/row"
sed -i.bak '/^| The shapes hold/r '"$src/row" "$src/FORK.md" && rm "$src/FORK.md.bak" "$src/row"
commit "$src" "Show a panel"
git -C "$src" push -q origin panel
bump --branch panel && fail "took a harness suite that skipped as one that passed"
grep -qF "did not run: crates/rune/tests/harness/panel.rs" "$work/out" || fail "did not name the harness suite that skipped"
[ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though a harness suite FORK.md lists skipped"
PANEL_SHOWS=1 bump --branch panel || fail "refused a harness suite that printed its pass"
grep -qxF "rune-bump:   ok crates/rune/tests/harness/panel.rs" "$work/out" || fail "did not take the harness suite's printed pass"

# A macOS GUI suite runs in the fork's tests workflow, asked for by name, where windows show.
if [ "$(uname -s)" != Darwin ]; then
  setup gui-suite
  src="$work/branch-src"
  git clone -q -b main "$work/fork.git" "$src"
  git -C "$src" checkout -q -b panel
  mkdir -p "$src/crates/rune/tests/macos_harness"
  printf 'pub fn main() {}\n' >"$src/crates/rune/tests/macos_harness/panel.rs"
  printf '| A panel keeps the app hidden | Inside Rune | `crates/rune/tests/macos_harness/panel.rs` (macOS) |\n' >"$src/row"
  sed -i.bak '/^| The shapes hold/r '"$src/row" "$src/FORK.md" && rm "$src/FORK.md.bak" "$src/row"
  commit "$src" "Keep the app hidden"
  git -C "$src" push -q origin panel
  fork_tests_logs "test tests::only_on_macos ... ok" "panel: skipped (set RUNE_GUI_TESTS=1 in a GUI session)"
  bump --branch panel && fail "took a GUI suite the fork's tests skipped as one that passed"
  grep -qF "workflow run fork-tests.yml -R test/rune --ref rune-bump/" "$work/gh-calls" || fail "did not run the fork's tests for a GUI suite"
  grep -qF -- "-f gui_suites=panel" "$work/gh-calls" || fail "did not ask the fork's tests to run the GUI suite FORK.md names"
  grep -qF "did not pass on their platform in https://github.com/test/rune/actions/runs/7: crates/rune/tests/macos_harness/panel.rs" "$work/out" || fail "did not name the GUI suite the fork's tests skipped"
  [ "$(fork_rev main)" = "$old_main" ] || fail "pushed main though a GUI suite FORK.md lists skipped"
  pin_unchanged || fail "moved the pin though a GUI suite FORK.md lists skipped"
  fork_tests_logs "test tests::only_on_macos ... ok" "panel: ok"
  bump --branch panel || fail "refused a GUI suite the fork's tests passed"
  grep -qxF "rune-bump:   ok crates/rune/tests/macos_harness/panel.rs on macOS" "$work/out" || fail "did not take the GUI suite's pass from the fork's tests"
fi

echo "rune-bump tests passed"
