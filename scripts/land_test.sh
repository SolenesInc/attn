#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
unset ATTN_AGENT ATTN_RUST_APP_PROFILE ATTN_RUST_ATTND_PROFILE ATTN_RUST_CLI_PROFILE KILN KILN_HOME KILN_SERVER KILN_PRIORITY
PATH="$(IFS=:; rest=""; for d in $PATH; do [[ -n "$d" && ! -x "$d/kiln" ]] && rest="${rest:+$rest:}$d"; done; printf '%s' "$rest")"
export PATH
tmp="${TMPDIR:-/tmp}"
work="$(mktemp -d "${tmp%/}/attn-land-test.XXXXXX")"
release_held_checks() {
  local fifo
  for fifo in "$work/soak-release" "$work/held-check/release"; do
    [ -p "$fifo" ] || continue
    exec 4<>"$fifo"
    echo release >&4
    exec 4>&-
  done
}
trap 'release_held_checks; rm -rf "$work"' EXIT

mkdir -p "$work/bin" "$work/repo"
cat >"$work/bin/make" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${2:-}" = compile-go ]; then
  if [ -n "${LAND_COMPILE:-}" ]; then
    read -r -t 60 _ <>"$LAND_COMPILE/tests-started" || { echo 'the landing tests did not start beside compile-go'; exit 1; }
    : >"$LAND_COMPILE/ended"
  fi
  exit "${LAND_COMPILE_EXIT:-0}"
fi
printf '%s\n' "$*" >>"$LAND_CHECK_LOG"
echo "make ran: $*"
if [ -n "${LAND_RUNNING_RECORDS:-}" ]; then grep -hF '"verdict": "running"' "$(git rev-parse --git-common-dir)"/attn-land-steps/*.json >"$LAND_RUNNING_RECORDS"; fi
if [ "$1" = check-native ] && [ -p "${LAND_CLIPPY_EXITS:-}" ]; then cat "$LAND_CLIPPY_EXITS" >/dev/null; fi
if [ -n "${LAND_CHECK_STOPS_GATE:-}" ]; then kill -TERM "$PPID"; fi
if [ "$1" = "${LAND_HELD_CHECK:-}" ]; then
  exec 7>"$LAND_HELD_CHECK_FIFOS/alive"
  echo started >"$LAND_HELD_CHECK_FIFOS/started"
  read -r _ <"$LAND_HELD_CHECK_FIFOS/release"
  echo survived >&7
fi
if [ "$1" = generate-types ]; then
  printf 'regenerated\n' >internal/protocol/generated.go
  exit 0
fi
if [ "$1" = generate-prompts ]; then
  printf '{"regenerated":true}\n' >internal/prompts/catalog.generated.json
  exit 0
fi
if [ -p "${LAND_GATE_AWAITS_SOAK:-}" ]; then
  read -r _ <"$LAND_GATE_AWAITS_SOAK"
  rm "$LAND_GATE_AWAITS_SOAK"
fi
[ "$1" != "${LAND_FAILING_CHECK:-}" ] || exit 1
exit "${LAND_CHECK_EXIT:-0}"
EOF
chmod +x "$work/bin/make"
cat >"$work/bin/go" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[ "$1 $2" = "tool test-history" ] || { echo "unexpected go $*" >&2; exit 2; }
case "$3" in
  capture)
    printf 'capture in %s: %s\n' "$(basename "$PWD")" "${*:4}" >>"$LAND_CHECK_LOG"
    while [ "$#" -gt 0 ]; do
      [ "$1" != --receipt-out ] || : >"$2"
      shift
    done
    ;;
  summary) echo 'PASS cargo example --lib (0.0s)' ;;
  land)
    shift 3
    units_out=""
    groups=()
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --units-out) units_out="$2"; shift 2 ;;
        --main) shift 2 ;;
        --group) groups+=(--group "$2"); shift 2 ;;
        *) echo "unexpected test-history land arg $1" >&2; exit 2 ;;
      esac
    done
    printf '%s\n' "land ${groups[*]}" >>"$LAND_CHECK_LOG"
    [ "${LAND_SELECT_EXIT:-0}" -eq 0 ] || exit "$LAND_SELECT_EXIT"
    [ -n "$units_out" ] || exit 2
    printf '%s' "${LAND_SELECTED-$selected}" >"$units_out"
    ;;
esac
EOF
chmod +x "$work/bin/go"
cat >"$work/bin/cargo" <<'EOF'
#!/usr/bin/env bash
printf 'cargo in %s: %s RUNE_PLATFORM=%s\n' "$(basename "$PWD")" "$*" "${RUNE_PLATFORM-}" >>"$LAND_CHECK_LOG"
if [ "$(basename "$PWD")" = native ] && [ -n "${LAND_HELD_APP:-}" ]; then
  exec 7>"$LAND_HELD_APP/alive"
  echo started >"$LAND_HELD_APP/started"
  read -r _ <"$LAND_HELD_APP/release"
  echo survived >&7
fi
if [ "$(basename "$PWD")" = "${LAND_BROKEN_WORKSPACE:-}" ]; then echo "the code of $LAND_BROKEN_WORKSPACE is broken"; exit 101; fi
[ "${RUNE_PLATFORM-}" != linux ] || exit "${LAND_CARGO_AS_LINUX_EXIT:-0}"
exit "${LAND_CARGO_EXIT:-0}"
EOF
chmod +x "$work/bin/cargo"
cat >"$work/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
  "workflow run")
    printf 'soak %s\n' "$*" >>"$LAND_CHECK_LOG"
    git --git-dir="$LAND_REMOTE" for-each-ref --format='%(refname)' refs/heads/land-scenarios >>"$LAND_SOAK_REFS"
    ;;
  "run list")
    case "$*" in
      *native-clippy.yml*)
        branch="$(sed -n 's/.* --branch \([^ ]*\).*/\1/p' <<<"$*")"
        pushed="$(git --git-dir="$LAND_REMOTE" rev-parse --verify --quiet "refs/heads/$branch")" || exit 0
        echo "clippy ran on $pushed" >>"$LAND_CHECK_LOG"
        echo 8
        ;;
      *) echo 7 ;;
    esac
    ;;
  "run view")
    case "$*" in
      "run view 8 --log-failed")
        [ -n "${LAND_CLIPPY_REJECTS:-}" ] || { printf 'Native clippy\tCargo clippy\t2026-12-23T21:11:41.0000000Z %s\n' '##[error]no apt layer'; exit 0; }
        printf 'Native clippy\tCargo clippy\t2026-12-23T21:13:34.7434738Z %s\n' \
          '    Checking demo v0.0.0' \
          'error: function `origin` is never used' \
          '  --> crates/demo/src/lib.rs:1:4' \
          'error: could not compile `demo` (lib) due to 1 previous error' \
          '##[error]Process completed with exit code 101.'
        ;;
      *) echo "https://example.invalid/runs/$3" ;;
    esac
    ;;
  "run watch")
    if [ "$3" = 8 ]; then
      if [ -n "${LAND_CLIPPY_HOLD:-}" ]; then
        echo watching >"$LAND_CLIPPY_HOLD/watching"
        read -r _ <>"$LAND_CLIPPY_HOLD/release"
      fi
      [ -n "${LAND_CLIPPY_REJECTS:-}${LAND_CLIPPY_BREAKS:-}" ] && [[ "$*" == *--exit-status* ]] && exit 1
      exit 0
    fi
    if [ -n "${LAND_SOAK_HOLD:-}" ]; then
      echo watching >"$LAND_SOAK_HOLD/watching"
      read -r _ <"$LAND_SOAK_HOLD/release"
    fi
    exit "${LAND_SOAK_EXIT:-0}"
    ;;
  "run cancel") printf 'soak %s\n' "$*" >>"$LAND_CHECK_LOG" ;;
  *) echo "unexpected gh $*" >&2; exit 2 ;;
esac
EOF
chmod +x "$work/bin/gh"
cat >"$work/bin/uname" <<'EOF'
#!/usr/bin/env bash
echo "${LAND_HOST_OS:-Linux}"
EOF
chmod +x "$work/bin/uname"
cat >"$work/bin/pnpm" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
case "$args" in
  *"real-app:linux status --provider ssh --target "*) exit "${LAND_RUNNER_REACH_EXIT:-0}" ;;
  *"real-app:linux soak "*)
    printf 'runner %s\n' "${args#*real-app:linux }" >>"$LAND_CHECK_LOG"
    case "$args" in
      *"--target ${LAND_RUNNER_BUSY:-none} "*"--turn-limit 0 "*|*"--target ${LAND_RUNNER_ALSO_BUSY:-none} "*"--turn-limit 0 "*)
        echo "Gave up after 0s waiting for the guest checkout land" >&2
        exit 75 ;;
    esac
    if [ -n "${LAND_RUNNER_GAVE_UP:-}" ]; then
      echo "Gave up after ${LAND_RUNNER_GAVE_UP}s waiting for the guest checkout land" >&2
      exit 75
    fi
    echo "Waited ${LAND_RUNNER_WAITED:-0}s for the guest checkout land" >&2
    scenarios=""
    case "$args" in *"--scenario "*) scenarios="${args#*--scenario }"; scenarios="${scenarios%% *}" ;; esac
    if [ -n "${LAND_RUNNER_HOLD:-}" ]; then
      echo "Scenario ${scenarios%%,*} passed in 2s"
      bash -c 'trap "echo \"runner child stopped\" >>\"\$LAND_CHECK_LOG\"; exit 143" TERM
        echo running >"$LAND_RUNNER_HOLD/watching"
        read -r _ <>"$LAND_RUNNER_HOLD/release"' &
      wait
    fi
    status=0
    for scenario in ${scenarios//,/ }; do
      if [ "$scenario" = "${LAND_RUNNER_CRASH_AT:-}" ]; then
        echo "  process didn't exit successfully: rustc (signal: 9, SIGKILL: kill)" >&2
        exit 1
      fi
      if [ "$scenario" = "${LAND_RUNNER_FAIL:-}" ]; then echo "Scenario $scenario failed in 3s"; status=1
      else echo "Scenario $scenario passed in 2s"; fi
    done
    exit "$status"
    ;;
  *) echo "unexpected pnpm $*" >&2; exit 2 ;;
esac
EOF
chmod +x "$work/bin/pnpm"
export PATH="$work/bin:$PATH"
unset ATTN_LAND_STEPS
export HOME="$work/home" XDG_CACHE_HOME="$work/cache"
mkdir -p "$HOME"
export LAND_CHECK_LOG="$work/checks" LAND_OTHER="$work/other"
export LAND_REMOTE="$work/remote" LAND_SOAK_REFS="$work/soak-refs"
export selected=$'go ./internal/example TestExample\ncargo example --lib'
selected_units="--unit go ./internal/example TestExample --unit cargo example --lib"
go_choice=('land --group go --group prompts' "landing-tests --no-go-vet $selected_units")
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
git init -q --bare "$work/remote"
cd "$work/repo"
git init -q
git config user.name 'Landing Test'
git config user.email 'landing@example.invalid'
git config core.hooksPath /dev/null
git switch -qc work
mkdir -p internal/example internal/removed scripts/lib internal/protocol/schema internal/prompts
printf 'package example\n' >internal/example/example.go
printf 'package example\n' >internal/example/other.go
printf 'package removed\n' >internal/removed/removed.go
printf 'module example.invalid/landing\n' >go.mod
printf 'baseline\n' >README.md
cp "$root/scripts/landing-tests" scripts/landing-tests
cp "$root/scripts/check-cloud-relay-privacy" scripts/check-cloud-relay-privacy
cp "$root/scripts/check-agent-docs" scripts/check-agent-docs
cp "$root/scripts/check-no-new-go" scripts/check-no-new-go
cp "$root/scripts/check-rust-target-tests" scripts/check-rust-target-tests
: >scripts/rust-target-tests
cat >scripts/native-clippy-on-linux <<EOF
#!/usr/bin/env bash
[ -z "\${LAND_CLIPPY_EXITS:-}" ] || exec 7>"\$LAND_CLIPPY_EXITS"
exec bash "$root/scripts/native-clippy-on-linux" "\$@"
EOF
chmod +x scripts/native-clippy-on-linux
mkfifo "$work/clippy-exits"
cp "$root/go-cgo-cflags" go-cgo-cflags
cat >scripts/landing-tests.sh <<'EOF'
#!/usr/bin/env bash
source scripts/lib/lock-fd.sh
compile_go_lock=""
options="$*"
if [[ "$options" == *' --go-after '* ]]; then
  compile_go_lock="${options#* --go-after }"
  compile_go_lock="${compile_go_lock%% *}"
fi
printf '%s\n' "landing-tests ${options/ --go-after $compile_go_lock/}" >>"$LAND_CHECK_LOG"
if [ -n "${LAND_COMPILE:-}" ]; then
  exec 7>"$LAND_COMPILE/alive" 8>"$compile_go_lock"
  ! lock_fd 8 -n || { echo 'the Go tests may start while compile-go runs' >&2; exit 1; }
  echo started >"$LAND_COMPILE/tests-started"
  if [ "${LAND_COMPILE_EXIT:-0}" != 0 ]; then
    read -r -t 60 _ <>"$LAND_COMPILE/release" || true
    echo survived >&7
    exit 1
  fi
  lock_fd 8
  [ -e "$LAND_COMPILE/ended" ] || { echo 'the Go tests may start before compile-go has ended' >&2; exit 1; }
fi
if [ -n "${LAND_HELD_CHECK:-}" ]; then
  read -r _ <"$LAND_HELD_CHECK_FIFOS/started"
  exec 9<"$LAND_HELD_CHECK_FIFOS/alive"
  trap '' TERM
  kill -STOP "$PPID"
  kill -TERM "$(ps -o ppid= -p "$PPID" | tr -d ' ')"
  read -r -t 60 _ <&9 || [ $? -le 128 ] || echo 'it was told to stop only after the landing tests had ended' >"$LAND_HELD_CHECK_FIFOS/alive"
  kill -CONT "$PPID"
fi
exit "${LAND_TESTS_EXIT:-0}"
EOF
chmod +x scripts/landing-tests.sh
cp "$root/scripts/land-linux.sh" scripts/land-linux.sh
cp "$root/scripts/lib/github-run.sh" "$root/scripts/lib/gate-steps.sh" "$root/scripts/lib/check-rust-paths.sh" scripts/lib/
cp "$root/scripts/in-gate-clone" scripts/in-gate-clone
printf '#!/bin/sh\n' >scripts/build-main-attnd
chmod +x scripts/build-main-attnd
cp "$root/scripts/lib/"{gate-clone,kiln,libghostty-vt,lock-fd,machine-cargo,machine-clone,rust-build-turn,sha256}.sh scripts/lib/
cp "$root/scripts/check-limits" scripts/check-limits
cp "$root/scripts/land-resolve.sh" scripts/land-resolve.sh
cp "$root/scripts/land-record.sh" scripts/land-record.sh
mkdir -p app/scripts/real-app-harness
cp "$root"/app/scripts/real-app-harness/{landing-scenarios,scenarioCatalog,matrixDigest}.mjs app/scripts/real-app-harness/
git add .
git commit -qm baseline
git remote add origin "$work/remote"
git push -q origin HEAD:main
git clone -q -b main "$work/remote" "$LAND_OTHER"
git -C "$LAND_OTHER" config user.name 'Other Landing'
git -C "$LAND_OTHER" config user.email 'other@example.invalid'

expect_output() {
  grep -qF -- "$1" "$work/output" || { echo "missing from the landing output: $1" >&2; cat "$work/output" >&2; exit 1; }
}

# 1. Retired scripts/land.sh refuses to run and guides callers to `land`.
if bash "$root/scripts/land.sh" >"$work/output" 2>&1; then
  echo 'retired scripts/land.sh exited 0' >&2
  exit 1
fi
expect_output 'scripts/land.sh is retired'
expect_output 'land guide'
expect_output 'ATTN_LAND_BASELINE=1 land'
expect_output 'If git'"'"'s pre-push hook sent you here after land'"'"'s gate passed'

# 2. .githooks/pre-push refuses plain pushes and ATTN_LANDING=1, and allows LAND_LANDING=1.
if bash "$root/.githooks/pre-push" <<<'refs/heads/work 1 refs/heads/main 2' >"$work/output" 2>&1; then
  echo 'pre-push allowed a plain push to main' >&2
  exit 1
fi
expect_output 'Land on main with land'
if ATTN_LANDING=1 bash "$root/.githooks/pre-push" <<<'refs/heads/work 1 refs/heads/main 2' >"$work/output" 2>&1; then
  echo 'pre-push still allowed ATTN_LANDING=1' >&2
  exit 1
fi
LAND_LANDING=1 bash "$root/.githooks/pre-push" <<<'refs/heads/work 1 refs/heads/main 2'

# 3. scripts/land-record.sh forwards arguments to scripts/pr-evidence.sh into $LAND_MEDIA.
if bash scripts/land-record.sh demo --instance dev >"$work/output" 2>&1; then
  echo 'land-record.sh succeeded without LAND_MEDIA' >&2
  exit 1
fi
cat >scripts/pr-evidence.sh <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >"$LAND_MEDIA/called.txt"
EOF
chmod +x scripts/pr-evidence.sh
mkdir -p "$work/media"
LAND_MEDIA="$work/media" bash scripts/land-record.sh demo --instance dev --seconds 5
grep -qxF "record --instance dev --seconds 5 --out $work/media/demo.mp4" "$work/media/called.txt"
# Empty optional flags must not crash under set -u on Bash 3.2.
LAND_MEDIA="$work/media" bash scripts/land-record.sh plain
grep -qxF "record --out $work/media/plain.mp4" "$work/media/called.txt"
# Reject path separators, dotfiles, and empty names.
for bad_name in 'sub/demo' '.hidden' '.mp4'; do
  if LAND_MEDIA="$work/media" bash scripts/land-record.sh "$bad_name" --instance dev >"$work/output" 2>&1; then
    echo "land-record.sh accepted invalid clip name $bad_name" >&2
    exit 1
  fi
done
rm -f scripts/pr-evidence.sh

# 4. scripts/land-resolve.sh regenerates generated conflicts (types before prompts) and refuses handwritten conflicts.
printf 'base\n' >internal/protocol/generated.go
printf '{"base":true}\n' >internal/prompts/catalog.generated.json
git add internal/protocol/generated.go internal/prompts/catalog.generated.json
git commit -qm 'Add generated fixtures'
git push -q origin HEAD:main
git -C "$LAND_OTHER" pull -q origin main
printf 'theirs\n' >"$LAND_OTHER/internal/protocol/generated.go"
printf '{"theirs":true}\n' >"$LAND_OTHER/internal/prompts/catalog.generated.json"
git -C "$LAND_OTHER" commit -qam 'Theirs generated'
git -C "$LAND_OTHER" push -q origin HEAD:main
printf 'ours\n' >internal/protocol/generated.go
printf '{"ours":true}\n' >internal/prompts/catalog.generated.json
git commit -qam 'Ours generated'
git fetch -q origin main
git rebase -q origin/main >/dev/null 2>&1 || true
: >"$LAND_CHECK_LOG"
bash scripts/land-resolve.sh >"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
diff -u <(printf 'generate-types\ngenerate-prompts\n') "$LAND_CHECK_LOG"
[ -z "$(git diff --name-only --diff-filter=U)" ]
GIT_EDITOR=true git rebase --continue >/dev/null 2>&1
grep -qxF 'regenerated' internal/protocol/generated.go
grep -qxF '{"regenerated":true}' internal/prompts/catalog.generated.json
git push -q origin HEAD:main

git -C "$LAND_OTHER" pull -q origin main
printf 'theirs-handwritten\n' >"$LAND_OTHER/README.md"
git -C "$LAND_OTHER" commit -qam 'Theirs README'
git -C "$LAND_OTHER" push -q origin HEAD:main
printf 'ours-handwritten\n' >README.md
git commit -qam 'Ours README'
git fetch -q origin main
git rebase -q origin/main >/dev/null 2>&1 || true
if bash scripts/land-resolve.sh >"$work/output" 2>&1; then
  echo 'land-resolve.sh accepted a handwritten conflict' >&2
  exit 1
fi
git rebase --abort
git reset -q --hard origin/main

# 5. scripts/land-gate.sh path selection, landing tests, and scenario runner behavior.
gate() {
  local message="$1"
  shift
  : >"$LAND_CHECK_LOG"
  git add -A
  git commit -qm "$message"
  : >"$work/output"
  env LAND_BASE="$(git rev-parse origin/main)" "$@" bash "$root/scripts/land-gate.sh" ${LAND_FLAGS:-} >>"$work/output" 2>&1 || { cat "$work/output" >&2; return 1; }
  git push -q origin HEAD:main
}

checks_beside_the_tests_last() {
  awk '!/^(check-(blood|go|mobile|native|rust)|test-scripts)( |$)/' "$1"
  awk '/^(check-(blood|go|mobile|native|rust)|test-scripts)( |$)/' "$1" | LC_ALL=C sort
}

expect_checks() {
  { [ "$#" -eq 0 ] || printf '%s\n' "$@"; } >"$work/expected"
  diff -u <(checks_beside_the_tests_last "$work/expected") <(checks_beside_the_tests_last "$LAND_CHECK_LOG")
}

printf '\n' >>internal/example/example.go
gate 'Go change'
expect_checks 'check-go GO_PACKAGES=./internal/example' "${go_choice[@]}"

git rm -q internal/example/other.go internal/removed/removed.go
gate 'Go deletions'
expect_checks 'check-go GO_PACKAGES=./internal/example' "${go_choice[@]}"

printf './internal/example TestListed\n' >scripts/rust-target-tests
printf 'package example\n\nfunc TestListed(t *testing.T) {}\n' >internal/example/listed_test.go
gate 'A test that the Rust daemon is judged by'
sed -i.bak 's/TestListed/TestRenamed/' internal/example/listed_test.go && rm internal/example/listed_test.go.bak
if gate 'That test renamed, its old name still listed' 2>/dev/null; then
  echo 'the gate let a landing rename a test that scripts/rust-target-tests names' >&2
  exit 1
fi
expect_output './internal/example TestListed'
git reset -q --hard origin/main

mkdir -p internal/example/testdata/fixture
printf 'package fixture\n' >internal/example/testdata/fixture/fixture_test.go
printf '\n' >>internal/example/example.go
gate 'Go change with a testdata fixture'
expect_checks 'check-go GO_PACKAGES=./internal/example' "${go_choice[@]}"

printf '\n' >>go.mod
gate 'Module change'
expect_checks "${go_choice[0]}" 'check-types' 'check-go GO_PACKAGES=./...' "${go_choice[1]}"

mkdir -p blood/example
printf 'namespace example\n' >blood/example/main.blood
gate 'Blood tool change'
expect_checks 'check-blood'

printf 'Workspace {}\n' >workspace.blood
gate 'Blood version change'
expect_checks 'check-types' 'check-blood'

mkdir -p app/scripts/real-app-harness
printf 'export {};\n' >app/scripts/real-app-harness/example.mjs
gate 'Harness change'
expect_checks 'check-harness' 'lint-js'

mkdir -p native/browser-runtime/src
printf 'export {};\n' >native/browser-runtime/src/example.ts
gate 'Browser runtime change'
expect_checks 'land --group native' 'lint-harness' 'check-browser-runtime' 'check-native' "landing-tests --app-crates  $selected_units"

package_from() { printf '[[package]]\nname = "%s"\nversion = "%s"\n%s\n' "$1" "$2" "${3:-}"; }
mkdir -p native/crates/demo/src
printf '[workspace]\n' >native/Cargo.toml
printf '[package]\n' >native/crates/demo/Cargo.toml
printf '\n' >native/crates/demo/src/lib.rs
gate 'Native workspace arrives'
expect_checks 'land --group native' 'lint-harness' 'check-native' "landing-tests --app-crates demo $selected_units"

printf '\n' >>native/crates/demo/src/lib.rs
gate 'Native crate change'
expect_checks 'land --group native' 'lint-harness' 'check-native' "landing-tests --app-crates demo $selected_units"

{ package_from demo 0.0.0; package_from rune 0.1.0 'source = "git+https://example.invalid/rune?rev=1#1"
'; } >native/Cargo.lock
gate 'The app takes a dependency from git'
{ package_from demo 0.0.0; package_from rune 0.1.0 'source = "git+https://example.invalid/rune?rev=2#2"
'; } >native/Cargo.lock
gate 'A dependency that every app crate may use moves to another revision'
expect_checks 'land --group native' 'lint-harness' 'check-native' "landing-tests $selected_units"

mkdir -p native/crates/attn-app/tests/wire/settings
printf '\n' >native/crates/attn-app/tests/wire.rs
printf '\n' >native/crates/attn-app/tests/wire/settings/example.rs
gate 'Wire test change'
expect_checks 'land --group native' 'lint-harness' 'check-native' "landing-tests --app-crates  --wire-as-linux-since $(git rev-parse HEAD~1) $selected_units"

mkdir -p rust/attnd-linked/bridge-transport/src
printf '\n' >rust/attnd-linked/bridge-transport/src/lib.rs
gate 'Linked crate change'
expect_checks 'land --group attnd-linked' 'lint-harness' 'check-rust' "landing-tests $selected_units"

registry='source = "registry+https://github.com/rust-lang/crates.io-index"
'
mkdir -p rust/{attnd,attn-chats,attn-modules}/src
printf '[package]\n' | tee rust/attnd/Cargo.toml rust/attn-chats/Cargo.toml >rust/attn-modules/Cargo.toml
printf 'const BUILD_HOST: &str = "/../../scripts/lib/rust-build-store.sh";\n' >rust/attn-chats/src/lib.rs
printf 'const BUILTIN: &str = "../../internal/modules/builtin";\nconst ROOT: &str = "../../internal/";\n' >rust/attn-modules/src/lib.rs
{ package_from attnd 0.0.0; package_from serde 1.0.0 "$registry"; } >rust/Cargo.lock
printf '[workspace]\n' >rust/Cargo.toml
gate 'The Rust workspace arrives'
expect_checks 'land --group rust' 'lint-harness' 'check-rust' "landing-tests --rust-crates attn-chats attn-modules attnd $selected_units"

printf '# every crate reads this file, and none is named by the change\n' >>rust/Cargo.toml
gate 'The Rust workspace manifest changes'
expect_checks 'land --group rust' 'lint-harness' 'check-rust' "landing-tests --rust-crates  $selected_units"

printf '\n' >rust/attnd/src/main.rs
gate 'Rust crate change'
expect_checks 'land --group rust' 'lint-harness' 'check-rust' "landing-tests --rust-crates attnd $selected_units"

{ package_from attnd 0.0.1; package_from new-in-attnd 1.0.0 "$registry"; package_from serde 1.0.0 "$registry"; } >rust/Cargo.lock
printf '\n' >>rust/attnd/Cargo.toml
gate 'A Rust crate takes a new dependency'
expect_checks 'land --group rust' 'lint-harness' 'check-rust' "landing-tests --rust-crates attnd $selected_units"

{ package_from attnd 0.0.1; package_from new-in-attnd 1.0.0 "$registry"; package_from serde 1.0.1 "$registry"; } >rust/Cargo.lock
gate 'A dependency that every Rust crate may use moves to another version'
expect_checks 'land --group rust' 'lint-harness' 'check-rust' "landing-tests $selected_units"

expect_steps() {
  node -e '
    const [folder, commit, verdict, ...names] = process.argv.slice(1)
    const fs = require("node:fs")
    const runs = fs.readdirSync(folder).map((name) => JSON.parse(fs.readFileSync(folder + "/" + name, "utf8")))
    const run = runs.find((run) => run.commit === commit)
    if (!run) throw new Error("no gate run of " + commit + " in " + folder)
    require("node:assert").deepStrictEqual([run.verdict, ...run.gate.steps.map((step) => step.name).sort()], [verdict, ...names.sort()])
    for (const seconds of [run.gate.seconds, ...run.gate.steps.flatMap((step) => [step.seconds, step.start])]) {
      if (!Number.isInteger(seconds)) throw new Error("not a number of seconds: " + seconds)
    }
    if (!run.machine || !(Date.parse(run.startedAt) > 0)) throw new Error("no machine or start in " + JSON.stringify(run))
  ' "$(git rev-parse --git-common-dir)/attn-land-steps" "$@"
}
expect_steps "$(git rev-parse HEAD)" passed choose-tests choose-script-tests lint-harness check-rust landing-tests
if grep -qF 'over its limit' "$work/output"; then echo 'a quick gate was named as slow' >&2; cat "$work/output" >&2; exit 1; fi

printf 'gate 0\n' >scripts/check-limits
printf '// a gate over its limit\n' >>rust/attnd/src/main.rs
gate 'A gate that takes longer than its limit'
grep -qE '^land: the gate took [0-9]+ min, over its limit of 0 min\. Longest steps: ([a-z-]+ [0-9]+ s(, |$)){3}' "$work/output" || { echo 'a gate over its limit did not name its steps' >&2; cat "$work/output" >&2; exit 1; }
cp "$root/scripts/check-limits" scripts/check-limits

mkdir -p cli
printf '[workspace]\n' >cli/Cargo.toml
ln -s ../cli rust/cli
git add cli/Cargo.toml rust/cli
for embedded in rust/attnd-linked/approval/src/lib.rs cli/attn/src/example.rs internal/colors/schemes/example.json internal/modules/builtin/example/module.toml internal/modules/builtin/example/logo.png internal/claudemod/mod/example.tsx internal/attndoc/testdata/golden/example.attndoc; do
  mkdir -p "$(dirname "$embedded")"
  printf '\n' >"$embedded"
  git add "$embedded"
  gate "A file that a Rust crate is built from: $embedded"
  grep -qw 'check-rust' "$LAND_CHECK_LOG" || { echo "a landing that changes $embedded did not build the Rust" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
  crates=""
  case "$embedded" in internal/modules/builtin/*) crates=attn-modules ;; esac
  grep -qF -- "--rust-crates $crates --" "$LAND_CHECK_LOG" || { echo "a landing that changes $embedded did not test the crates that name its folder: $crates" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
done

git mv internal/modules/builtin/example internal/modules/moved
gate 'A folder that a Rust crate reads moves away'
grep -qF -- '--rust-crates attn-modules --unit' "$LAND_CHECK_LOG" || { echo 'a landing that moves files away did not test the crate that names their old folder' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }

# scripts/land-recheck.sh checks the Rust when both the landing and what arrived on main change what that check reads.
recheck() {
  : >"$LAND_CHECK_LOG"
  env LAND_CHECKED_BASE="$1" LAND_BASE="$2" "${@:3}" bash "$root/scripts/land-recheck.sh" >"$work/output" 2>&1
}
expect_no_build() {
  [ ! -s "$LAND_CHECK_LOG" ] || { echo "a recheck built the Rust although only $1 touches it" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
}
recheck HEAD~2 HEAD~1
expect_checks check-rust
grep -qE '"kind": "recheck", .*"clones": \["[^"]+/gate-clone-clippy-[^"]+"\], .*"verdict": "passed", .*"name": "check-rust"' "$(git rev-parse --git-common-dir)"/attn-land-steps/*.json || { echo 'a recheck left no record of its clone and its step' >&2; exit 1; }
recheck HEAD~1 HEAD~1
expect_no_build 'the landing'
mkdir -p scripts/harnesslint
printf 'package main\n' >scripts/harnesslint/main.go
git add scripts
git commit -qm 'A change to what the harness lint reads'
printf 'more\n' >>README.md
git commit -qam 'A landing that the changed lint never read'
recheck HEAD~2 HEAD~1
expect_checks lint-harness
git reset -q --hard HEAD~2
recheck HEAD~2 HEAD~1 LAND_CHECK_EXIT=2 && { echo 'a recheck whose Rust does not build exited 0' >&2; exit 1; }
printf 'more\n' >>README.md
git commit -qam 'A landing without Rust'
recheck HEAD~2 HEAD~1
expect_no_build 'what arrived'
git reset -q --hard HEAD~1
printf '\n' >>scripts/lib/rust-build-store.sh
git add scripts
git commit -qm 'A landing in the Rust group that no check of the Rust reads'
recheck HEAD~2 HEAD~1
expect_no_build 'what arrived'
git reset -q --hard HEAD~1
mkdir -p rust/attnd-linked/bridge-transport/src
printf '// changed\n' >>rust/attnd-linked/bridge-transport/src/lib.rs
git add rust
git commit -qm 'A landing outside the Rust group that the check of the Rust reads'
recheck HEAD~2 HEAD~1
expect_checks check-rust
git reset -q --hard HEAD~1

mkdir -p mobile/core/src
printf 'export {};\n' >mobile/core/src/example.ts
gate 'Phone change'
expect_checks 'lint-harness' 'check-mobile'

mkdir -p pty-host/src
printf '\n' >pty-host/src/example.rs
gate 'PTY host change'
expect_checks 'land --group pty-host --group rust' 'lint-harness' "landing-tests --rust-crates attn-chats $selected_units"

mkdir -p scripts/harnesslint
printf '\n' >scripts/harnesslint/allow.txt
gate 'Harness lint allowance change'
expect_checks lint-harness

mkdir -p sdk/plugin/src
printf 'export {};\n' >sdk/plugin/src/example.ts
gate 'SDK change'
expect_checks lint-js

mkdir -p scripts internal/protocol/schema internal/prompts
printf 'true\n' >scripts/example.sh
printf 'schema\n' >internal/protocol/schema/example.tsp
printf 'prompt\n' >internal/prompts/example.md
gate 'Scripts and generated inputs'
expect_checks 'land --group prompts --group native --group rust' 'check-types' "check-prompts PROMPT_READERS_BASE=$(git rev-parse HEAD~1)" 'check-native' 'check-rust' "landing-tests --rust-crates  --app-crates  $selected_units"

mkdir -p internal/setting
printf 'setting\n' >internal/setting/example.txt
gate 'Settings declaration change'
expect_checks 'land --group rust' 'check-types' 'check-rust' "landing-tests --rust-crates  $selected_units"

mkdir -p blood/surfacegen
printf 'kind\n' >blood/surfacegen/example.txt
gate 'Surface catalog change'
expect_checks 'check-types' "check-prompts PROMPT_READERS_BASE=$(git rev-parse HEAD~1)" 'check-blood'

printf 'Home Gateway\n' >internal/protocol/schema/home_gateway.tsp
gate 'HomeGateway API change'
expect_checks 'land --group old-phones --group native --group rust' "check-types" "check-home-gateway-compat HOME_GATEWAY_COMPAT_BASE=$(git rev-parse HEAD~1)" "check-native" "check-rust" "landing-tests --rust-crates  --app-crates  $selected_units"

mkdir -p internal/store
printf 'schema\n' >internal/store/schema.sql
gate 'Store schema change'
expect_checks 'land --group store-schema --group rust' "check-migrations MIGRATION_BASE=$(git rev-parse HEAD~1)" "check-schema" "check-rust" "landing-tests --rust-crates  $selected_units"

mkdir -p scripts/lib
printf 'true\n' >scripts/lib/shared.sh
printf 'bash scripts/example.sh\nsource scripts/lib/shared.sh\n' >scripts/example_test.sh
printf 'source scripts/lib/shared.sh\n' >scripts/other_test.sh
printf 'true\n' >scripts/unrelated_test.sh
gate 'Script tests arrive'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/example_test.sh scripts/other_test.sh scripts/unrelated_test.sh'

printf '\n' >>scripts/example.sh
gate 'Script change'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/example_test.sh'
expect_output 'script test scripts/example_test.sh, for scripts/example.sh'

printf '\n' >>scripts/lib/shared.sh
gate 'Shared script change'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/example_test.sh scripts/other_test.sh'

mkdir -p .github/workflows fixtures
printf 'on: push\n' >.github/workflows/example.yml
printf 'one\n' >fixtures/one.txt
printf 'grep -q push "$root/.github/workflows/example.yml"\ncp -R "$root/fixtures" "$work"\n' >scripts/reads_test.sh
gate 'Script test that reads checkout files arrives'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/reads_test.sh'

printf '\n' >>scripts/example.sh
printf '\n' >>.github/workflows/example.yml
gate 'Script and workflow change'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/example_test.sh scripts/reads_test.sh'
expect_output 'script test scripts/reads_test.sh, for .github/workflows/example.yml'

printf 'two\n' >fixtures/two.txt
gate 'Change inside a directory a script test reads'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/reads_test.sh'

printf 'source scripts/lib/deep.sh\n' >scripts/chain.sh
printf 'true\n' >scripts/lib/deep.sh
printf 'bash scripts/chain.sh\n' >scripts/chain_test.sh
gate 'Chained script test arrives'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/chain_test.sh'

printf '\n' >>scripts/lib/deep.sh
gate 'Change to a script a tested script sources'
expect_checks 'test-scripts SCRIPT_TESTS=scripts/chain_test.sh'
expect_output 'script test scripts/chain_test.sh, for scripts/lib/deep.sh'

printf 'true\n' >scripts/lonely.sh
gate 'Script no test names'
expect_checks
expect_output 'no script test names scripts/lonely.sh; main runs every script test after the landing'

printf '\n' >>README.md
gate 'Documentation change'
expect_checks

no_land_scenario_refs() {
  [ -z "$(git --git-dir="$work/remote" for-each-ref refs/heads/land-scenarios)" ] || { echo 'the scenario run left its ref on the remote' >&2; exit 1; }
}

mkdir -p app/scripts/real-app-harness
printf '// changed\n' >app/scripts/real-app-harness/scenario-native-row-overview.mjs
: >"$LAND_SOAK_REFS"
gate 'Change a scenario'
grep -qF 'soak workflow run acceptance-soak.yml' "$LAND_CHECK_LOG" || { echo 'a changed scenario did not run before the push' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF -- '-f scenarios=native-row-overview -f repeat=1' "$LAND_CHECK_LOG" || { echo 'the soak did not name the changed scenario' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF 'check-harness' "$LAND_CHECK_LOG" || { echo 'the gate did not run beside the scenarios' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF refs/heads/land-scenarios/ "$LAND_SOAK_REFS" || { echo 'the soak ran before its ref reached the remote' >&2; exit 1; }
no_land_scenario_refs
expect_output 'passed on CI'

printf '// changed\n' >app/scripts/real-app-harness/scenario-native-quick-capture.mjs
gate 'Change a macOS-only scenario'
if grep -qF 'soak' "$LAND_CHECK_LOG"; then echo 'a macOS-only scenario ran on Linux' >&2; exit 1; fi
expect_output 'scenario native-quick-capture changed and does not run on Linux'

mkdir -p .agents/skills/drive-attn/features .claude/skills
ln -s ../../.agents/skills/drive-attn .claude/skills/drive-attn
printf '## Tests\n\n- Wire: `internal/example/example_wire_test.go`.\n- Scenario: `native-row-overview`, `native-quick-capture`, `native-tile-windows`.\n' >.agents/skills/drive-attn/features/example.md
printf '\n' >>internal/example/example.go
gate 'Change the product and a feature file that lists scenarios'
if grep -qF 'soak' "$LAND_CHECK_LOG"; then echo 'a landing ran a scenario that it does not change' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; fi

printf '\n' >>internal/example/example.go
ATTN_LAND_BASELINE=1 gate 'Go change landed on the baseline'
expect_checks 'check-go GO_PACKAGES=./internal/example' 'landing-tests --no-go-vet go prompts'
expect_output 'running the baseline landing tests (ATTN_LAND_BASELINE=1)'

printf '\n' >>internal/example/example.go
gate 'Go change when choosing fails' LAND_SELECT_EXIT=1
expect_checks 'land --group go --group prompts' 'check-go GO_PACKAGES=./internal/example' 'landing-tests --no-go-vet go prompts'
expect_output 'choosing landing tests failed; running the baseline groups go prompts'

printf '\n' >>internal/example/example.go
gate 'Go change whose record shows while the gate runs' LAND_RUNNING_RECORDS="$work/running-records"
node -e '
  const [seen, folder] = process.argv.slice(1)
  const [record, ...others] = require("node:fs").readFileSync(seen, "utf8").trim().split("\n").map((line) => JSON.parse(line))
  require("node:assert").deepStrictEqual([others.length, record.verdict, record.kind, record.folder], [0, "running", "gate", folder])
  if (!(record.pid > 0)) throw new Error("no process id in " + JSON.stringify(record))
' "$work/running-records" "$(git rev-parse --show-toplevel)"
if grep -qF '"verdict": "running"' "$(git rev-parse --git-common-dir)"/attn-land-steps/*.json; then echo 'a gate that ended still says that it runs' >&2; exit 1; fi

mv "$(git rev-parse --git-common-dir)/attn-land-steps" "$work/kept-records"
: >"$(git rev-parse --git-common-dir)/attn-land-steps"
printf '\n' >>internal/example/example.go
gate 'Go change whose record cannot be written'
expect_checks 'check-go GO_PACKAGES=./internal/example' "${go_choice[@]}"
expect_output 'the record of this gate was not written'
rm "$(git rev-parse --git-common-dir)/attn-land-steps"
mv "$work/kept-records" "$(git rev-parse --git-common-dir)/attn-land-steps"

printf '\n' >>internal/example/example.go
gate 'Go change when choosing writes nothing' LAND_SELECTED=
expect_checks 'land --group go --group prompts' 'check-go GO_PACKAGES=./internal/example' 'landing-tests --no-go-vet go prompts'
expect_output 'choosing landing tests failed; running the baseline groups go prompts'

refuses() {
  local changing="${3:-internal/example/example.go}"
  printf '\n' >>"$changing"
  git add -A
  git commit -qm "$1"
  : >"$work/failure"
  if env LAND_BASE="$(git rev-parse origin/main)" "$2" "${@:4}" bash "$root/scripts/land-gate.sh" >>"$work/failure" 2>&1; then
    echo "gate exited 0 despite $1" >&2
    exit 1
  fi
  git reset -q --hard origin/main
}

: >"$LAND_CHECK_LOG"
mkdir -p internal/daemon
printf 'package daemon\n\nfunc TestNew(t *testing.T) {}\n' >internal/daemon/new_test.go
refuses 'a new Go test of the daemon' LAND_CHECK_EXIT=0 internal/daemon/new_test.go
grep -qF './internal/daemon TestNew' "$work/failure" && [ ! -s "$LAND_CHECK_LOG" ] || { echo 'the gate did not refuse a new Go test of the daemon before its other checks' >&2; cat "$work/failure" "$LAND_CHECK_LOG" >&2; exit 1; }
refuses 'a failed Go check' LAND_CHECK_EXIT=1 internal/example/example.go
grep -qF 'make ran: check-go' "$work/failure" || { echo 'the failed Go check left no output' >&2; cat "$work/failure" >&2; exit 1; }
mkdir -p native/crates/demo/src rust/attnd/src
for rust_source in native/crates/demo/src/lib.rs rust/attnd/src/main.rs; do
  rust_check="${rust_source%%/*}"
  refuses "a failed check-$rust_check beside passing landing tests" "LAND_FAILING_CHECK=check-$rust_check" "$rust_source"
  grep -qF "make ran: check-$rust_check" "$work/failure" || { echo "the failed check-$rust_check left no output" >&2; cat "$work/failure" >&2; exit 1; }
done
for source in check-mobile:mobile/core/src/example.ts test-scripts:scripts/example.sh; do
  failing="${source%%:*}"
  printf '// so that landing tests run\n' >>internal/example/example.go
  refuses "a failed $failing beside passing landing tests" "LAND_FAILING_CHECK=$failing" "${source#*:}"
  grep -qF "make ran: $failing" "$work/failure" || { echo "the failed $failing left no output" >&2; cat "$work/failure" >&2; exit 1; }
done
refuses 'a failed landing test beside passing Go checks' LAND_TESTS_EXIT=1 internal/example/example.go
node -e '
  const fs = require("node:fs")
  const folder = process.argv[1]
  const runs = fs.readdirSync(folder).map((name) => JSON.parse(fs.readFileSync(folder + "/" + name, "utf8")))
  const failed = runs.map((run) => run.gate.steps.filter((step) => step.failed).map((step) => step.name).join())
  for (const step of ["check-go", "landing-tests"]) if (!failed.includes(step)) throw new Error("no gate run says that " + step + " failed: " + failed)
' "$(git rev-parse --git-common-dir)/attn-land-steps"
grep -qF 'make ran: check-go' "$work/failure" || { echo 'the Go checks left no output' >&2; cat "$work/failure" >&2; exit 1; }
refuses 'a changed scenario that fails on CI' LAND_SOAK_EXIT=1 app/scripts/real-app-harness/scenario-native-row-overview.mjs
grep -qF 'gh run view 7 --log-failed' "$work/failure" || { echo 'the failed scenario did not say how to read it' >&2; cat "$work/failure" >&2; exit 1; }
no_land_scenario_refs
mkdir -p rust/attnd/src
printf '// a landing test fails\n' >>rust/attnd/src/main.rs
git add -A
git commit -qm 'Rust change whose landing tests fail'
failed_commit="$(git rev-parse HEAD)"
if LAND_TESTS_EXIT=1 LAND_BASE="$(git rev-parse origin/main)" bash "$root/scripts/land-gate.sh" >"$work/failure" 2>&1; then
  echo 'a gate whose landing tests failed exited 0' >&2
  exit 1
fi
expect_steps "$failed_commit" failed choose-tests choose-script-tests lint-harness check-rust landing-tests
git reset -q --hard origin/main

printf '// the gate is stopped\n' >app/stopped.ts
git add -A
git commit -qm 'App change whose gate is stopped during its first check'
stopped_commit="$(git rev-parse HEAD)"
if LAND_CHECK_STOPS_GATE=1 LAND_BASE="$(git rev-parse origin/main)" bash "$root/scripts/land-gate.sh" >"$work/failure" 2>&1; then
  echo 'a stopped gate exited 0' >&2
  exit 1
fi
expect_steps "$stopped_commit" stopped choose-tests
git reset -q --hard origin/main

mkdir "$work/held-check" "$work/stopped-gate"
mkfifo "$work/held-check/alive" "$work/held-check/started" "$work/held-check/release"
for held in check-native:native/crates/demo/src/lib.rs check-rust:rust/attnd/src/main.rs check-go:internal/example/example.go check-mobile:mobile/core/src/example.ts test-scripts:scripts/example.sh; do
  printf '// so that landing tests run\n' >>internal/example/example.go
  exec 5<>"$work/held-check/alive" 6<"$work/held-check/alive" 5>&-
  refuses "a stop while ${held%%:*} runs beside the landing tests" "TMPDIR=$work/stopped-gate" "${held#*:}" LAND_HELD_CHECK="${held%%:*}" LAND_HELD_CHECK_FIFOS="$work/held-check"
  exec 4<>"$work/held-check/release"
  echo release >&4
  after_the_stop="$(cat <&6)"
  exec 4>&- 6<&-
  [ -z "$after_the_stop" ] || { echo "a stopped gate left its ${held%%:*} running: $after_the_stop" >&2; exit 1; }
  [ -z "$(ls "$work/stopped-gate")" ] || { echo 'a stopped gate left files behind' >&2; ls "$work/stopped-gate" >&2; exit 1; }
done
refuses 'a failed Go compile' LAND_COMPILE_EXIT=1 internal/example/example.go

mkdir "$work/compile"
mkfifo "$work/compile/alive" "$work/compile/tests-started" "$work/compile/release"
exec 5<>"$work/compile/alive" 6<"$work/compile/alive" 5>&-
printf '\n' >>internal/example/example.go
gate 'Go change whose landing tests start beside compile-go' LAND_COMPILE="$work/compile"
rm "$work/compile/ended"
refuses 'a failed Go compile beside the landing tests' LAND_COMPILE_EXIT=1 internal/example/example.go LAND_COMPILE="$work/compile"
exec 4<>"$work/compile/release"
echo release >&4
after_the_failure="$(cat <&6)"
exec 4>&- 6<&-
[ -z "$after_the_failure" ] || { echo 'a failed Go compile left the landing tests running' >&2; exit 1; }

records="$(git rev-parse --git-common-dir)/attn-land-scenarios"
record_for_landing() {
  printf '%s/%s' "$records" "$(git diff origin/main...HEAD | git patch-id --verbatim | cut -d' ' -f1)"
}

mkdir "$work/soak-hold"
mkfifo "$work/soak-hold/watching" "$work/soak-release"
ln -s "$work/soak-release" "$work/soak-hold/release"
printf '// gate fails\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
git add -A
git commit -qm 'Scenario change whose gate fails while its scenario runs'
: >"$LAND_CHECK_LOG"
: >"$work/output"
if env LAND_BASE="$(git rev-parse origin/main)" LAND_SOAK_HOLD="$work/soak-hold" LAND_GATE_AWAITS_SOAK="$work/soak-hold/watching" LAND_CHECK_EXIT=1 bash "$root/scripts/land-gate.sh" >>"$work/output" 2>&1; then
  echo 'a gate failure exited 0' >&2
  exit 1
fi
grep -qxF 'soak run cancel 7' "$LAND_CHECK_LOG" || { echo 'a failed gate did not cancel the running scenarios' >&2; cat "$LAND_CHECK_LOG" "$work/output" >&2; exit 1; }
expect_output 'stopped the scenario step'
no_land_scenario_refs
[ ! -e "$(record_for_landing)" ] || { echo 'a stopped scenario step recorded a pass' >&2; exit 1; }

# Scenario pass record survives a rebase with the same diff, and invalidates when diff changes.
: >"$LAND_CHECK_LOG"
: >"$work/output"
env LAND_BASE="$(git rev-parse origin/main)" bash "$root/scripts/land-gate.sh" >>"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
grep -qF 'soak workflow run' "$LAND_CHECK_LOG" || { echo 'the scenario did not run' >&2; cat "$work/output" >&2; exit 1; }
grep -qxF 'native-row-overview github https://example.invalid/runs/7' "$(record_for_landing)" || { echo 'a passed scenario left no pass record' >&2; exit 1; }
git -C "$LAND_OTHER" pull -q origin main
printf 'moved\n' >"$LAND_OTHER/moved.md"
git -C "$LAND_OTHER" add -A
git -C "$LAND_OTHER" commit -qm 'Main moves before the gate runs again'
git -C "$LAND_OTHER" push -q origin HEAD:main
git fetch -q origin main
git rebase -q origin/main
: >"$LAND_CHECK_LOG"
: >"$work/output"
env LAND_BASE="$(git rev-parse origin/main)" bash "$root/scripts/land-gate.sh" >>"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
if grep -qF soak "$LAND_CHECK_LOG"; then echo 'an unchanged diff ran its scenario again after a rebase' >&2; cat "$work/output" >&2; exit 1; fi
expect_output 'scenario native-row-overview passed on this diff already: https://example.invalid/runs/7'
grep -qF 'check-harness' "$LAND_CHECK_LOG" || { echo 'a gate with recorded scenarios skipped its checks' >&2; exit 1; }
printf 'changed diff\n' >>README.md
git add -A
git commit -q --amend --no-edit
: >"$LAND_CHECK_LOG"
: >"$work/output"
env LAND_BASE="$(git rev-parse origin/main)" bash "$root/scripts/land-gate.sh" >>"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
grep -qF 'soak workflow run' "$LAND_CHECK_LOG" || { echo 'a changed diff did not run its scenario again' >&2; cat "$work/output" >&2; exit 1; }
git push -q origin HEAD:main

git config attn.landRunner ssh:runner.invalid
printf '\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
gate 'Change a scenario on the landing runner' LAND_RUNNER_WAITED=7
grep -qE '^runner soak --provider ssh --target runner.invalid --checkout land --turn-limit 654 --scenario native-row-overview --out ' "$LAND_CHECK_LOG" || { echo 'the scenario did not run on the landing runner' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
if grep -qF 'workflow run' "$LAND_CHECK_LOG"; then echo 'a scenario that passed on the landing runner ran on CI' >&2; exit 1; fi
expect_output 'scenario native-row-overview passed on runner.invalid in 2s'
expect_output 's, 7s of it waiting for other landings'
grep -rqE '^native-row-overview ssh:runner.invalid /.*/runner.log$' "$records" || { echo 'a scenario that passed on the landing runner left no pass record' >&2; exit 1; }

printf '\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
printf '// busy runner\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
gate 'Change a scenario while the landing runner stays busy past the turn limit' LAND_RUNNER_GAVE_UP=655
grep -qF -- '-f scenarios=native-row-overview -f repeat=1' "$LAND_CHECK_LOG" || { echo 'a landing that gave up its wait for the landing runner did not run on CI' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
expect_output "waited 655s for a turn on the landing runner runner.invalid, past its 654s limit, so the scenarios run on CI's Linux instead"
grep -qE '^native-row-overview github ' "$(ls -t "$records"/* | head -1)" || { echo 'a scenario that passed on CI after the wait left no pass record' >&2; exit 1; }

printf '\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
gate 'Change a scenario while the landing runner is down' LAND_RUNNER_REACH_EXIT=255
if grep -qF runner "$LAND_CHECK_LOG"; then echo 'a scenario ran on an unreachable landing runner' >&2; exit 1; fi
grep -qF -- '-f scenarios=native-row-overview -f repeat=1' "$LAND_CHECK_LOG" || { echo 'an unreachable landing runner did not fall back to CI' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
expect_output 'the landing runner runner.invalid cannot be reached'

git config --add attn.landRunner ssh:second.invalid
printf '// two runners\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
gate 'Change a scenario while the first of two landing runners is busy' LAND_RUNNER_BUSY=runner.invalid
grep -qE '^runner soak --provider ssh --target runner.invalid --checkout land --turn-limit 0 ' "$LAND_CHECK_LOG" || { echo 'a landing with two runners waited on the first one' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
expect_output 'the landing runner runner.invalid is busy with another landing'
expect_output 'scenario native-row-overview passed on second.invalid in 2s'
if grep -qF 'workflow run' "$LAND_CHECK_LOG"; then echo 'a scenario that passed on the second landing runner ran on CI' >&2; exit 1; fi
grep -rqE '^native-row-overview ssh:second.invalid ' "$records" || { echo 'a scenario that passed on the second landing runner left no pass record' >&2; exit 1; }

printf '// both busy\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
gate 'Change a scenario while both landing runners are busy' LAND_RUNNER_BUSY=runner.invalid LAND_RUNNER_ALSO_BUSY=second.invalid
grep -qE '^runner soak --provider ssh --target runner.invalid --checkout land --turn-limit 654 ' "$LAND_CHECK_LOG" || { echo 'a landing that found every runner busy did not wait for the first' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
expect_output 'scenario native-row-overview passed on runner.invalid in 2s'
git config --unset-all attn.landRunner
git config attn.landRunner ssh:runner.invalid

printf '// one of two fails\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
printf '// one of two fails\n' >>app/scripts/real-app-harness/scenario-native-tile-windows.mjs
gate 'Change two scenarios while one fails on the landing runner' LAND_RUNNER_FAIL=native-tile-windows
[ "$(grep -c '^runner soak ' "$LAND_CHECK_LOG")" = 1 ] && grep -qE -- '--scenario (native-row-overview,native-tile-windows|native-tile-windows,native-row-overview) ' "$LAND_CHECK_LOG" || { echo 'the landing runner did not run every scenario in one run' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF -- '-f scenarios=native-tile-windows -f repeat=1' "$LAND_CHECK_LOG" || { echo 'only the scenario that failed on the landing runner should run on CI' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
expect_output 'scenario native-tile-windows failed on runner.invalid in 3s, so it runs again on CI'
grep -rqE '^native-row-overview ssh:runner.invalid ' "$records" || { echo 'a scenario that passed beside a failed one left no pass record' >&2; exit 1; }
no_land_scenario_refs

printf '// runner dies\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
printf '// runner dies\n' >>app/scripts/real-app-harness/scenario-native-tile-windows.mjs
gate 'Change two scenarios while the landing runner dies before the last one' LAND_RUNNER_CRASH_AT=native-row-overview
grep -qF -- '-f scenarios=native-row-overview -f repeat=1' "$LAND_CHECK_LOG" || { echo 'a scenario the landing runner did not finish should run on CI' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
expect_output 'scenario native-row-overview did not finish on runner.invalid, because a compiler was killed there, most likely for lack of memory, so it runs again on CI'
record="$(grep -rlE '^native-row-overview github ' "$records" | xargs ls -t | head -1)"
grep -qE '^native-tile-windows ssh:runner.invalid ' "$record" || { echo 'the scenario the landing runner finished left no pass record' >&2; cat "$record" >&2; exit 1; }
if grep -qE '^native-row-overview ssh:' "$record"; then echo 'a scenario the landing runner did not finish was recorded as passed there' >&2; exit 1; fi

export LAND_RUNNER_FAIL=native-row-overview
refuses 'a scenario that fails on the landing runner and on CI' LAND_SOAK_EXIT=1 app/scripts/real-app-harness/scenario-native-row-overview.mjs
unset LAND_RUNNER_FAIL
grep -qF 'gh run view 7 --log-failed' "$work/failure" || { echo 'the scenario that failed on CI did not block the landing' >&2; cat "$work/failure" >&2; exit 1; }
no_land_scenario_refs

mkdir "$work/runner-hold"
mkfifo "$work/runner-hold/watching" "$work/runner-hold/release"
printf '// gate fails on the runner\n' >>app/scripts/real-app-harness/scenario-native-row-overview.mjs
printf '// gate fails on the runner\n' >>app/scripts/real-app-harness/scenario-native-tile-windows.mjs
git add -A
git commit -qm 'Scenario change whose gate fails while it runs on the landing runner'
: >"$LAND_CHECK_LOG"
: >"$work/output"
if env LAND_BASE="$(git rev-parse origin/main)" LAND_RUNNER_HOLD="$work/runner-hold" LAND_GATE_AWAITS_SOAK="$work/runner-hold/watching" LAND_CHECK_EXIT=1 bash "$root/scripts/land-gate.sh" >>"$work/output" 2>&1; then
  echo 'a gate failure exited 0' >&2
  exit 1
fi
grep -qxF 'runner child stopped' "$LAND_CHECK_LOG" || { echo 'a failed gate did not stop the processes of the scenario on the landing runner' >&2; cat "$LAND_CHECK_LOG" "$work/output" >&2; exit 1; }
first="$(sed -n 's/^runner soak .*--scenario \([^,]*\),.*/\1/p' "$LAND_CHECK_LOG")"
[ -n "$first" ] || { echo 'the landing runner did not run both scenarios in one run' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
[ "$(cut -d' ' -f1 "$(record_for_landing)")" = "$first" ] || { echo 'a stopped landing runner must keep the pass it finished and record no other' >&2; cat "$(record_for_landing)" >&2; exit 1; }
git reset -q --hard origin/main

printf '// native\n' >>native/crates/demo/src/lib.rs
gate 'Native change' LAND_SELECTED='cargo .'
if grep -qF runner "$LAND_CHECK_LOG"; then echo 'a native change ran the wire suite on the landing runner, though the wire suite gives the same result on every host' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; fi

git config --unset-all attn.landRunner
no_land_clippy_refs() {
  [ -z "$(git --git-dir="$work/remote" for-each-ref refs/heads/land-clippy)" ] || { echo 'Linux clippy left its branch on the remote' >&2; exit 1; }
}
printf '// from a Mac\n' >>native/crates/demo/src/lib.rs
gate 'Native change landed from a Mac whose clone names no landing runner' LAND_HOST_OS=Darwin LAND_CLIPPY_EXITS="$work/clippy-exits"
grep -qxF "clippy ran on $(git rev-parse HEAD)" "$LAND_CHECK_LOG" || { echo 'a native change landed from a Mac did not run Linux clippy on the landing' >&2; cat "$LAND_CHECK_LOG" "$work/output" >&2; exit 1; }
expect_output 'Linux clippy passed: https://example.invalid/runs/8'
no_land_clippy_refs

printf '\n' >>internal/example/example.go
gate 'Go change landed from a Mac' LAND_HOST_OS=Darwin
if grep -qF clippy "$LAND_CHECK_LOG"; then echo 'a landing without native code ran Linux clippy' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; fi

printf '// while GitHub is broken\n' >>native/crates/demo/src/lib.rs
gate 'Native change landed from a Mac while GitHub cannot run clippy' LAND_HOST_OS=Darwin LAND_CLIPPY_BREAKS=1 LAND_CLIPPY_EXITS="$work/clippy-exits"
expect_output "https://example.invalid/runs/8 gave no clippy verdict, so CI's Linux Native job runs clippy on this landing instead"

mkdir "$work/clippy-hold"
mkfifo "$work/clippy-hold/watching" "$work/clippy-hold/release"
printf '// while clippy is slow\n' >>native/crates/demo/src/lib.rs
gate 'Native change landed from a Mac while Linux clippy is slow' LAND_HOST_OS=Darwin LAND_CLIPPY_HOLD="$work/clippy-hold" LAND_GATE_AWAITS_SOAK="$work/clippy-hold/watching"
expect_output 'Linux clippy was still running when every other check had passed'
grep -qxF 'soak run cancel 8' "$LAND_CHECK_LOG" || { echo 'the gate left Linux clippy running' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
no_land_clippy_refs

export LAND_CLIPPY_REJECTS=1 LAND_CLIPPY_EXITS="$work/clippy-exits"
refuses 'code that Linux clippy rejects' LAND_HOST_OS=Darwin native/crates/demo/src/lib.rs
unset LAND_CLIPPY_REJECTS LAND_CLIPPY_EXITS
grep -qF 'function `origin` is never used' "$work/failure" && grep -qF 'native-clippy-on-linux: Linux clippy rejects this landing' "$work/failure" || { echo 'the landing Linux clippy rejected did not say why' >&2; cat "$work/failure" >&2; exit 1; }
no_land_clippy_refs

git config attn.landRunner runner.invalid
refuses 'a landing runner that names no runner' GIT_CONFIG_NOSYSTEM=1 app/scripts/real-app-harness/scenario-native-row-overview.mjs
grep -qF 'set it to github or ssh:<target>' "$work/failure" || { cat "$work/failure" >&2; exit 1; }
git config --unset attn.landRunner

# 6. scripts/landing-tests.sh standalone options.
mkdir -p "$work/tests-repo/scripts/lib"
cd "$work/tests-repo"
git init -q
cp "$root/scripts/landing-tests" "$root/scripts/landing-tests.sh" "$root/scripts/native-wire-as-linux" "$root/scripts/refuse-full-list" scripts/
cp "$root/scripts/lib/"{gate-clone,gate-steps,kiln,libghostty-vt,lock-fd,machine-cargo,machine-clone,rust-build-turn,sha256,testworld-programs}.sh scripts/lib/
# The memory of the machine must not decide here whether builds take turns: attnd's stand-in waits for the app's build below.
sed -i.bak 's/^memory_for_two_rust_builds_gb=.*/memory_for_two_rust_builds_gb=0/' scripts/lib/rust-build-turn.sh
cat >scripts/lib/rust-build-store.sh <<'EOF'
[ "$*" != 'entry rust-attnd' ] || { echo "$LAND_ATTND_ENTRY"; exit 0; }
[ "$*" != 'entry attn' ] || { echo "$LAND_ATTN_ENTRY"; exit 0; }
case "$*" in 'entry attn-module-check' | 'entry attn-app') echo "$LAND_NATIVE_ENTRY/${ATTN_RUST_APP_PROFILE:-source}"; exit 0 ;; esac
[ "$*" != 'build-env rust-attnd' ] || { echo 'ATTN_STORE_VARIABLE=set'; exit 0; }
case "${2:-}" in
  rust-attnd) profile="${ATTN_RUST_ATTND_PROFILE:-}" ;;
  attn) profile="${ATTN_RUST_CLI_PROFILE:-}" ;;
  attn-module-check | attn-app | attn-cef-helper) profile="${ATTN_RUST_APP_PROFILE:-}" ;;
  *) profile='' ;;
esac
printf 'store %s of %s in %s with tests of %s\n' "$*" "$profile" "$PWD" "$ATTN_RUST_TESTS_TOO" >>"$LAND_CHECK_LOG"
case "$*" in 'provide attn-module-check' | 'provide attn-app') mkdir -p "$LAND_NATIVE_ENTRY/${ATTN_RUST_APP_PROFILE:-source}"; : >"$LAND_NATIVE_ENTRY/${ATTN_RUST_APP_PROFILE:-source}/$2" ;; esac
[ -z "${LAND_COMPILE:-}" ] || echo "$2" >"$LAND_COMPILE/reached"
[ -n "${LAND_HELD_APP:-}" ] || exit 0
exec 3<>"$LAND_HELD_APP/started"
# The word comes at once. The second is only how often this looks whether the app's job, which leads a process group, still lives.
until read -r -t 1 _ <&3; do
  ps -A -o ppid=,pid=,pgid= | awk -v gate="$(cat "$LAND_HELD_APP/gate")" '$1 == gate && $2 == $3 { lives = 1 } END { exit !lives }' || { : >"$LAND_HELD_APP/died"; break; }
done
exit 1
EOF
cat >>scripts/lib/lock-fd.sh <<'EOF'
eval "locks_$(declare -f lock_fd)"
lock_fd() {
  [ -z "${LAND_COMPILE:-}" ] || [ "$*" != 7 ] || echo waits >"$LAND_COMPILE/reached"
  locks_lock_fd "$@"
}
EOF
cat >scripts/build-libghostty-vt.sh <<'EOF'
#!/usr/bin/env bash
echo "library in $PWD" >>"$LAND_CHECK_LOG"
case "$PWD" in *"${LAND_CLONE_WITHOUT_LIBRARY:-no such clone}"*) echo "no library in $LAND_CLONE_WITHOUT_LIBRARY"; exit 1 ;; esac
EOF
chmod +x scripts/build-libghostty-vt.sh
export LAND_ATTND_ENTRY="$work/attnd-entry" LAND_ATTN_ENTRY="$work/attn-entry" LAND_NATIVE_ENTRY="$work/native-entry"
mkdir -p "$LAND_NATIVE_ENTRY/debug"
cat >scripts/test-go.sh <<'EOF'
#!/usr/bin/env bash
[ -z "${LAND_COMPILE:-}" ] || [ -e "$LAND_COMPILE/ended" ] || echo 'Go ran before compile-go had ended' >>"$LAND_CHECK_LOG"
if [ "$1" = --provide-test-binaries ]; then
  echo "programs of the Go tests with $(ls "$LAND_NATIVE_ENTRY/debug" | paste -sd' ' -)" >>"$LAND_CHECK_LOG"
  printf 'fake-attn\nfake-agent\nfake-host\n\n\n\n\n\nfake-pty-host\n' >"$2"
  exit 0
fi
printf '%s\n' "$*" >>"$LAND_CHECK_LOG"
while [ "$#" -gt 0 ]; do
  [ "$1" != --receipt-out ] || : >"$2"
  shift
done
EOF
chmod +x scripts/test-go.sh
: >"$LAND_CHECK_LOG"
scripts/landing-tests.sh --unit 'go ./internal/example TestExample' --unit 'go ./cmd/attnd TestOne' --unit 'go ./cmd/attnd TestTwo' >/dev/null
if grep -F -- ./internal/example "$LAND_CHECK_LOG" | grep -qF -- '-vet=off'; then
  echo 'landing tests run by hand left out the vet of go test' >&2
  exit 1
fi
[ "$(grep -F -- ./cmd/attnd "$LAND_CHECK_LOG" | grep -cvF -- '-vet=off')" = 1 ] || { echo 'expected exactly one ./cmd/attnd run to keep the vet of go test' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
: >"$LAND_CHECK_LOG"
scripts/landing-tests.sh --no-go-vet --unit 'go ./internal/example TestExample' >/dev/null
grep -qF -- '-vet=off' "$LAND_CHECK_LOG" || { echo '--no-go-vet kept the vet of go test' >&2; exit 1; }

mkdir -p internal/daemon/deeper
printf 'package daemon\n\nfunc TestModulesOpen(t *testing.T) {}\n\nfunc TestModulesClose(t *testing.T) {}\n\nfunc TestOther(t *testing.T) {}\n' >internal/daemon/modules_test.go
printf 'package deeper\n\nfunc TestModulesDeeper(t *testing.T) {}\n' >internal/daemon/deeper/deeper_test.go
git add internal
: >"$LAND_CHECK_LOG"
scripts/landing-tests.sh modules >"$work/output"
[ "$(grep -oE -- '-run [^ ]+ \./internal/daemon$' "$LAND_CHECK_LOG" | sort | paste -sd' ' -)" = '-run ^(TestModulesClose)$ ./internal/daemon -run ^(TestModulesOpen)$ ./internal/daemon' ] || { echo 'the group modules did not run each test of its package whose name starts with TestModules' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }

mkdir -p native
: >"$LAND_CHECK_LOG"
scripts/landing-tests.sh --unit 'cargo example --lib' --unit 'cargo .' --unit 'cargo example --test wire' >"$work/output"
[ "$(grep -c '^capture ' "$LAND_CHECK_LOG")" = 1 ] && grep -qE '^capture in native: cargo --side-by-side --receipt-out [^ ]+ -- --no-fail-fast --workspace$' "$LAND_CHECK_LOG" || { echo 'cargo . did not run the whole workspace once, from native/, in place of the narrower cargo units' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
: >"$LAND_CHECK_LOG"
mkdir -p rust/attnd-linked
: >"$LAND_CHECK_LOG"
scripts/landing-tests.sh --unit 'cargo .' --unit 'cargo rust/attnd-linked' --unit 'cargo rust' >"$work/output"
grep -qE '^capture in native: cargo --side-by-side --receipt-out [^ ]+ -- --no-fail-fast --workspace$' "$LAND_CHECK_LOG" && grep -qE '^capture in attnd-linked: cargo --receipt-out [^ ]+ -- --no-fail-fast --workspace$' "$LAND_CHECK_LOG" || { echo 'cargo rust/attnd-linked did not run its whole workspace from rust/attnd-linked/ beside the native one' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qE '^capture in rust: cargo --side-by-side --receipt-out [^ ]+ -- --no-fail-fast --workspace --exclude attn-testworld$' "$LAND_CHECK_LOG" || { echo 'cargo rust did not run the whole rust/ workspace from rust/ beside the native one' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
mkdir -p rust/attn-chats
printf '[package]\n' >rust/attn-chats/Cargo.toml
ran() {
  : >"$LAND_CHECK_LOG"
  scripts/landing-tests.sh "$@" >"$work/output"
  sed -nE 's/^capture in ([^:]+): cargo .*-- --no-fail-fast /\1 /p' "$LAND_CHECK_LOG" | LC_ALL=C sort | paste -sd';' -
}
expect_ran() {
  local want="$1" got
  shift
  got="$(ran "$@")"
  [ "$got" = "$want" ] || { echo "landing-tests.sh $* ran '$got', want '$want'" >&2; exit 1; }
}
expect_ran 'rust -p attnd -p attn-git' --rust-crates 'attnd attn-git' --unit 'cargo rust'
expect_ran 'rust -p attn-chats' --rust-crates 'attn-chats' --unit 'cargo rust' --unit 'cargo attn-chats --test play'
expect_ran 'rust -p attn-chats --test play;rust -p attnd' --rust-crates 'attnd' --unit 'cargo rust' --unit 'cargo attn-chats --test play'
expect_ran 'native --workspace;rust -p attn-chats --test play' --unit 'cargo .' --unit 'cargo attn-chats --test play'
expect_ran 'rust -p attn-chats --test play' --rust-crates '' --unit 'cargo rust' --unit 'cargo attn-chats --test play'
expect_ran '' --rust-crates '' --unit 'cargo rust'
mkdir -p rust/attn-testworld
printf '[package]\n' >rust/attn-testworld/Cargo.toml
testworld_units=(--unit 'cargo attn-testworld --test wire snooze::wakes' --unit 'cargo attn-testworld --test wire snooze::sleeps')
testworld_run='rust -p attn-testworld --test wire -- --exact snooze::wakes snooze::sleeps'
expect_ran "rust --workspace --exclude attn-testworld;$testworld_run" --unit 'cargo rust' "${testworld_units[@]}"
expect_ran "$testworld_run;rust -p attnd" --rust-crates 'attnd attn-testworld' --unit 'cargo rust' "${testworld_units[@]}"
expect_ran "$testworld_run" --rust-crates 'attn-testworld' --unit 'cargo rust' "${testworld_units[@]}"
expect_ran 'native -p attn-ui -p attn-tile' --app-crates 'attn-ui attn-tile' --unit 'cargo .' --unit 'cargo attn-ui --test wire'
expect_ran '' --app-crates '' --unit 'cargo .'

# In the gate the Rust tests and the debug attnd build in the machine's clone; by hand, and once attnd is stored, they do not.
tests_clone="$XDG_CACHE_HOME/attn/gate-clone-tests-cargo"
[ ! -e "$tests_clone" ] || { echo 'landing tests by hand used the clone for gates' >&2; exit 1; }
app_tests_clone="$XDG_CACHE_HOME/attn/gate-clone-app-tests-cargo"
printf '[workspace]\n' >native/Cargo.toml
git add -A
git -c user.name=test -c user.email=test@example.invalid commit -qm fixture
in_the_gate() { ATTN_LAND_STEPS="$work/clone-steps" ran "$@"; }
[ "$(in_the_gate "${testworld_units[@]}")" = "$testworld_run" ]
for program in rust-attnd attn; do
  grep -qF "store provide $program of debug in $tests_clone " "$LAND_CHECK_LOG" || { echo "the gate did not build $program for the tests of the testworld" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
done
[ "$(in_the_gate --rust-crates attn-chats --unit 'cargo rust' --unit 'go ./cmd/attnd TestOne')" = 'rust -p attn-chats' ]
grep -qxF "store provide rust-attnd of debug in $tests_clone with tests of  -p attn-chats" "$LAND_CHECK_LOG" || { echo 'the gate did not build the debug attnd in its clone with the tests of the changed crate beside it' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qxF "library in $tests_clone" "$LAND_CHECK_LOG" || { echo 'the clone has no libghostty-vt, which the PTY host needs' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
[ "$(git -C "$tests_clone" rev-parse HEAD)" = "$(git rev-parse HEAD)" ] || { echo 'the clone is not on the commit of the landing' >&2; exit 1; }
[ "$(in_the_gate --rust-crates 'attnd attn-chats' --unit 'cargo rust' --unit 'go ./cmd/attnd TestOne')" = 'rust -p attnd -p attn-chats' ]
grep -qxF "store provide rust-attnd of debug in $tests_clone with tests of  -p attnd -p attn-chats" "$LAND_CHECK_LOG" || { echo "the gate did not build attnd's tests beside attnd" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF "store provide attn of debug in $tests_clone " "$LAND_CHECK_LOG" || { echo 'the gate did not build a debug CLI in its clone' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
# The app builds beside attnd. Here attnd's build waits until the app's has started, and then fails.
mkdir "$work/held-app"
mkfifo "$work/held-app/alive" "$work/held-app/started" "$work/held-app/release"
exec 5<>"$work/held-app/alive" 6<"$work/held-app/alive" 5>&-
if LAND_HELD_APP="$work/held-app" ATTN_LAND_STEPS="$work/clone-steps" bash -c 'echo $$ >"$LAND_HELD_APP/gate"; exec scripts/landing-tests.sh "$@"' gate --unit 'cargo .' --unit 'go ./cmd/attnd TestOne' >/dev/null 2>&1; then echo 'the gate went on without attnd' >&2; exit 1; fi
[ ! -e "$work/held-app/died" ] || { echo "the app's job ended before its build started" >&2; exit 1; }
exec 4<>"$work/held-app/release"
echo release >&4
after_the_failure="$(cat <&6)"
exec 4>&- 6<&-
[ -z "$after_the_failure" ] || { echo "a gate that failed left the app's build running" >&2; exit 1; }
both_jobs() { ATTN_LAND_STEPS="$work/clone-steps" scripts/landing-tests.sh --unit 'cargo .' --unit 'cargo rust' --unit 'go ./cmd/attnd TestOne' >"$work/output" 2>&1; }
both_jobs || { echo 'the tests of the app and of the daemon did not pass beside each other' >&2; cat "$work/output" >&2; exit 1; }
for workspace in native rust; do
  if LAND_BROKEN_WORKSPACE="$workspace" both_jobs; then echo "the gate passed with broken code in $workspace/" >&2; exit 1; fi
  expect_output "the code of $workspace is broken"
  expect_output 'landing tests failed'
done
if LAND_CLONE_WITHOUT_LIBRARY=gate-clone-app-tests both_jobs; then echo "the gate passed without a clone for the app's tests" >&2; exit 1; fi
expect_output 'no library in gate-clone-app-tests'
expect_output 'landing tests failed'
rm -f "$work/compile/ended"
mkfifo "$work/compile/reached"
exec 7>"$work/compile-go.lock"
flock 7 2>/dev/null || perl -MFcntl=:flock -e 'open(my $lock, ">&=", 7) or die; flock($lock, LOCK_EX) or die'
(
  exec 5<>"$work/compile/reached"
  for _ in rust-attnd attn 'the testworld waits' 'the Go tests wait'; do read -r -t 60 _ <&5 || exit 1; done
  : >"$work/compile/ended"
) &
compile_go=$!
exec 7>&-
LAND_COMPILE="$work/compile" in_the_gate --go-after "$work/compile-go.lock" "${testworld_units[@]}" --unit 'go ./cmd/attnd TestOne' >/dev/null
wait "$compile_go" || { echo 'the gate did not build attnd and then wait with every use of Go while compile-go ran' >&2; exit 1; }
if grep -qF 'Go ran before' "$LAND_CHECK_LOG"; then echo 'the landing tests ran Go before compile-go had ended' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; fi
mkdir "$LAND_ATTND_ENTRY" "$LAND_ATTN_ENTRY"
: >"$LAND_ATTND_ENTRY/attnd"
: >"$LAND_ATTN_ENTRY/attn"
exec 9>"$tests_clone.lock"
flock 9 2>/dev/null || perl -MFcntl=:flock -e 'open(my $lock, ">&=", 9) or die; flock($lock, LOCK_EX) or die'
[ "$(in_the_gate --app-crates attn-ui --unit 'cargo .')" = 'native -p attn-ui' ]
grep -qxF "library in $app_tests_clone" "$LAND_CHECK_LOG" || { echo "the gate did not build the app's tests in their own clone" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
in_the_gate --unit 'go ./cmd/attnd TestOne' >/dev/null
exec 9>&-
if grep -q '^store provide' "$LAND_CHECK_LOG"; then echo 'the gate built an attnd that is stored' >&2; exit 1; fi
mkdir -p "$tests_clone/rust/target/debug/examples"
touch "$tests_clone/rust/target/debug/examples/"{backend_driver,bridge_driver}
in_the_gate --unit 'go ./internal/ptybackend TestOne' >/dev/null
grep -qE '^cargo in rust: build .*backend_driver.*bridge_driver' "$LAND_CHECK_LOG" || { echo 'the gate did not build the Rust drivers in its clone' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
if LAND_CARGO_EXIT=101 ATTN_LAND_STEPS="$work/clone-steps" scripts/landing-tests.sh --unit 'go ./internal/ptybackend TestOne' >/dev/null 2>&1; then echo 'the gate went on without the Rust drivers' >&2; exit 1; fi
tests_of_the_apps_programs=(--unit 'go ./internal/daemon TestModulesPass' --unit 'go ./cmd/attnd TestTheNativeAppStarts')
if LAND_CLONE_WITHOUT_LIBRARY=gate-clone-app-tests ATTN_LAND_STEPS="$work/clone-steps" scripts/landing-tests.sh "${tests_of_the_apps_programs[@]}" >"$work/output" 2>&1; then echo "the gate passed although it could not build the app's programs for the Go tests" >&2; exit 1; fi
expect_output 'no library in gate-clone-app-tests'
in_the_gate "${tests_of_the_apps_programs[@]}" >/dev/null
for program in attn-module-check attn-app; do
  grep -qF "store provide $program of debug in $app_tests_clone " "$LAND_CHECK_LOG" || { echo "the gate did not build $program for the Go tests in the app's clone" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
done
grep -qxF 'programs of the Go tests with attn-app attn-module-check' "$LAND_CHECK_LOG" || { echo "the Go tests' programs were built before those of the app were stored" >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
in_the_gate "${tests_of_the_apps_programs[@]}" >/dev/null
if grep -qE '^(store provide|library in) ' "$LAND_CHECK_LOG"; then echo 'the gate entered a clone for programs that are stored' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; fi
mkdir -p native/crates/attn-app/tests/wire/settings
printf '\n' >native/crates/attn-app/tests/wire/settings/example.rs
git add -A
git -c user.name=test -c user.email=test@example.invalid commit -qm 'Wire test change'
wire_as_linux() { ATTN_LAND_STEPS="$work/clone-steps" scripts/landing-tests.sh --app-crates "$1" --wire-as-linux-since "$(git rev-parse HEAD~1)" --unit 'cargo .' >"$work/output" 2>"$work/failure"; }
: >"$LAND_CHECK_LOG"
wire_as_linux attn-app
grep -qxF 'cargo in native: test -p attn-app --test wire -- wire::settings::example:: RUNE_PLATFORM=linux' "$LAND_CHECK_LOG" || { echo 'the gate did not run the changed wire tests acting as Linux' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
if LAND_CARGO_AS_LINUX_EXIT=1 wire_as_linux attn-app; then echo 'a changed wire test that fails acting as Linux passed the landing tests' >&2; exit 1; fi
grep -qF 'these wire tests fail acting as Linux' "$work/output" && grep -qF 'repro: scripts/native-wire-as-linux' "$work/failure" || { echo 'the wire tests that failed acting as Linux left no hint' >&2; cat "$work/output" "$work/failure" >&2; exit 1; }
if wire_as_linux ''; then echo 'landing tests that did not run the changed wire tests as Linux passed' >&2; exit 1; fi

: >"$LAND_CHECK_LOG"
ATTN_LAND_STEPS="$work/steps" scripts/landing-tests.sh --unit 'cargo example --test wire' >"$work/output"
[ "$(sed 's/^[0-9]* [0-9]* //' "$work/steps")" = $'cargo example --test wire build\ncargo example --test wire run' ] || { echo 'the landing tests did not record how long a cargo unit took to build and to run' >&2; cat "$work/steps" >&2; exit 1; }
if LAND_CARGO_EXIT=101 scripts/landing-tests.sh --unit 'cargo example --test wire' >"$work/output" 2>&1; then echo 'a cargo unit whose build failed passed on a second try' >&2; exit 1; fi
: >"$work/steps"
ATTN_LAND_STEPS="$work/steps" scripts/landing-tests.sh --unit 'cargo example --doc' >"$work/output"
[ "$(sed 's/^[0-9]* [0-9]* //' "$work/steps")" = 'cargo example --doc run' ] || { echo 'the landing tests built doc tests, which cargo refuses to build ahead' >&2; cat "$work/steps" >&2; exit 1; }
grep -qF -- "--unit cargo example --test wire --receipt-out" "$LAND_CHECK_LOG" && grep -qF -- '-- --no-fail-fast -p example --test wire' "$LAND_CHECK_LOG" || { echo 'a cargo unit did not run its own target' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
if scripts/landing-tests.sh --unit 'cargo example' >"$work/output" 2>&1; then echo 'a cargo unit without a target ran' >&2; exit 1; fi
expect_output "'cargo .', 'cargo rust/attnd-linked', 'cargo rust', 'cargo <package> --lib', 'cargo <package> --doc', 'cargo <package> --test|--bin <name>' or 'cargo attn-testworld --test wire <test>'"

# 7. When kiln is configured, land-gate.sh, land-recheck.sh, and landing-tests.sh bypass gate clones,
# set KILN_PRIORITY=landing, and fall back to local gate clones under KILN=local.
mkdir -p "$work/kiln-bin" "$work/kiln-home"
printf 'https://kiln.invalid\n' >"$work/kiln-home/server"
printf 'secret-key\n' >"$work/kiln-home/key"
printf '#!/usr/bin/env bash\nexit 0\n' >"$work/kiln-bin/kiln"
cat >"$work/kiln-bin/cargo" <<'EOF'
#!/usr/bin/env bash
printf 'kiln-cargo in %s (priority=%s): %s\n' "$PWD" "${KILN_PRIORITY:-}" "$*" >>"$LAND_CHECK_LOG"
exit 0
EOF
chmod +x "$work/kiln-bin/kiln" "$work/kiln-bin/cargo"

rm -rf "$tests_clone" "$app_tests_clone" "$LAND_ATTND_ENTRY" "$LAND_ATTN_ENTRY" "$LAND_NATIVE_ENTRY/debug/attn-app" "$LAND_NATIVE_ENTRY/debug/attn-module-check"
mkdir -p rust/target/debug/examples
touch rust/target/debug/examples/{backend_driver,bridge_driver}
real_tests_repo="$(pwd -P)"
: >"$LAND_CHECK_LOG"
KILN_HOME="$work/kiln-home" PATH="$PATH:$work/kiln-bin" ATTN_LAND_STEPS="$work/kiln-steps" \
  scripts/landing-tests.sh --rust-crates attn-chats --app-crates attn-ui \
  --unit 'cargo rust' --unit 'cargo .' --unit 'go ./internal/ptybackend TestOne' --unit 'go ./internal/daemon TestModulesPass' >"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
[ ! -e "$tests_clone" ] && [ ! -e "$app_tests_clone" ] || { echo 'landing-tests with kiln configured created gate clones' >&2; exit 1; }
grep -qF "store provide rust-attnd of debug in $real_tests_repo with tests of " "$LAND_CHECK_LOG" || { echo 'landing-tests with kiln did not provide debug attnd directly in the worktree' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF "store provide attn-module-check of debug in $real_tests_repo " "$LAND_CHECK_LOG" || { echo 'landing-tests with kiln did not provide attn-module-check directly in the worktree' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF "kiln-cargo in $real_tests_repo/rust (priority=landing): test -p attn-chats --tests --no-run" "$LAND_CHECK_LOG" || { echo 'landing-tests with kiln did not route rust tests through kiln with KILN_PRIORITY=landing and matching --tests order' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF "kiln-cargo in $real_tests_repo/native (priority=landing): test -p attn-ui --tests --no-run" "$LAND_CHECK_LOG" || { echo 'landing-tests with kiln did not route native tests through kiln with KILN_PRIORITY=landing' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF "kiln-cargo in $real_tests_repo/rust (priority=landing): build --locked -p attn-terminals --example backend_driver -p attn-links --example bridge_driver" "$LAND_CHECK_LOG" || { echo 'landing-tests with kiln did not route Rust drivers through kiln' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }

# Under KILN=local, landing-tests falls back cleanly to local gate clones without invoking kiln's cargo wrapper.
: >"$LAND_CHECK_LOG"
KILN=local KILN_HOME="$work/kiln-home" PATH="$PATH:$work/kiln-bin" ATTN_LAND_STEPS="$work/kiln-steps" \
  scripts/landing-tests.sh --rust-crates attn-chats --unit 'cargo rust' --unit 'go ./cmd/attnd TestOne' >"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
[ -d "$tests_clone" ] || { echo 'KILN=local did not fall back to the local gate clone' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
! grep -qF 'kiln-cargo' "$LAND_CHECK_LOG" || { echo 'KILN=local still invoked kiln cargo wrapper' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
grep -qF 'cargo in ' "$LAND_CHECK_LOG" || { echo 'KILN=local did not run local cargo in the gate clone' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }

# land-gate.sh and land-recheck.sh prepend kiln's bin to PATH, run make check-rust / check-native directly in worktree
# (no in-gate-clone, no build-main-attnd) when kiln is configured, and restore build-main-attnd under KILN=local.
(
  cd "$work/repo"
  real_gate_repo="$(pwd -P)"
  printf '#!/usr/bin/env bash\necho "in-gate-clone ran: $*" >>"$LAND_CHECK_LOG"\nexit 99\n' >scripts/in-gate-clone
  printf '#!/usr/bin/env bash\necho "build-main-attnd ran" >>"$LAND_CHECK_LOG"\n' >scripts/build-main-attnd
  chmod +x scripts/in-gate-clone scripts/build-main-attnd
  mkdir -p "$work/kiln-make-bin"
  cat >"$work/kiln-make-bin/make" <<'EOF'
#!/usr/bin/env bash
printf '%s (cwd=%s priority=%s cargo=%s)\n' "$*" "$(pwd -P)" "${KILN_PRIORITY:-}" "$(command -v cargo)" >>"$LAND_CHECK_LOG"
exit 0
EOF
  cat >"$work/kiln-make-bin/setsid" <<'EOF'
#!/usr/bin/env bash
exec "$@"
EOF
  cat >"$work/kiln-make-bin/uname" <<'EOF'
#!/usr/bin/env bash
if [ "${1:-}" = -s ]; then echo Linux; else /usr/bin/uname "$@"; fi
EOF
  chmod +x "$work/kiln-make-bin/make" "$work/kiln-make-bin/setsid" "$work/kiln-make-bin/uname"
  printf '// kiln gate change\n' >>rust/attnd/src/main.rs
  printf '// kiln native change\n' >>native/crates/demo/src/lib.rs
  git add rust/attnd/src/main.rs native/crates/demo/src/lib.rs
  git commit -qm 'Kiln-enabled Rust and native gate check'
  : >"$LAND_CHECK_LOG"
  KILN_HOME="$work/kiln-home" PATH="$work/kiln-make-bin:$PATH:$work/kiln-bin" LAND_BASE="$(git rev-parse origin/main)" \
    bash "$root/scripts/land-gate.sh" 2>&1 | tee "$work/output" >/dev/null || { cat "$work/output" >&2; exit 1; }
  ! grep -qF 'in-gate-clone ran' "$LAND_CHECK_LOG" || { echo 'land-gate.sh with kiln used in-gate-clone' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
  ! grep -qF 'build-main-attnd ran' "$LAND_CHECK_LOG" || { echo 'land-gate.sh with kiln started build-main-attnd' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
  grep -qF "check-rust (cwd=$real_gate_repo priority=landing cargo=$work/kiln-bin/cargo)" "$LAND_CHECK_LOG" || { echo 'land-gate.sh with kiln did not run check-rust directly with KILN_PRIORITY=landing and kiln cargo first on PATH' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
  grep -qF "check-native (cwd=$real_gate_repo priority=landing cargo=$work/kiln-bin/cargo)" "$LAND_CHECK_LOG" || { echo 'land-gate.sh with kiln did not run check-native directly with KILN_PRIORITY=landing and kiln cargo first on PATH' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }

  # Under KILN=local on Linux (without Rust changes that trigger mocked in-gate-clone exit 99), land-gate.sh still starts build-main-attnd.
  printf '\n' >>README.md
  git add README.md
  git commit -qm 'Docs change for build-main-attnd fallback check'
  : >"$LAND_CHECK_LOG"
  KILN=local KILN_HOME="$work/kiln-home" PATH="$work/kiln-make-bin:$PATH:$work/kiln-bin" LAND_BASE="$(git rev-parse HEAD~1)" \
    bash "$root/scripts/land-gate.sh" 2>&1 | tee "$work/output" >/dev/null || { cat "$work/output" >&2; exit 1; }
  grep -qF 'build-main-attnd ran' "$LAND_CHECK_LOG" || { echo 'land-gate.sh under KILN=local did not start build-main-attnd on Linux' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }

  printf '// second kiln gate change\n' >>rust/attnd/src/main.rs
  git add rust/attnd/src/main.rs
  git commit -qm 'Second kiln Rust change for recheck'
  : >"$LAND_CHECK_LOG"
  KILN_HOME="$work/kiln-home" PATH="$work/kiln-make-bin:$PATH:$work/kiln-bin" LAND_CHECKED_BASE="$(git rev-parse HEAD~3)" LAND_BASE="$(git rev-parse HEAD~2)" \
    bash "$root/scripts/land-recheck.sh" >"$work/output" 2>&1 || { cat "$work/output" >&2; exit 1; }
  ! grep -qF 'in-gate-clone ran' "$LAND_CHECK_LOG" || { echo 'land-recheck.sh with kiln used in-gate-clone' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
  grep -qF "check-rust (cwd=$real_gate_repo priority=landing cargo=$work/kiln-bin/cargo)" "$LAND_CHECK_LOG" || { echo 'land-recheck.sh with kiln did not run check-rust directly with KILN_PRIORITY=landing and kiln cargo first on PATH' >&2; cat "$LAND_CHECK_LOG" >&2; exit 1; }
)

# Failing Go and cargo units print diagnostic repro and history commands rather than a single-run rerun.
cat >"$work/bin/go" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[ "$1 $2" = "tool test-history" ] || { echo "unexpected go $*" >&2; exit 2; }
case "$3" in
  capture)
    while [ "$#" -gt 0 ]; do
      [ "$1" != --receipt-out ] || : >"$2"
      shift
    done
    exit 1
    ;;
  summary)
    if [ "${LAND_SUMMARY_KIND:-go}" = cargo ]; then
      echo 'FAIL cargo example --test wire (0.2s)'
    else
      echo 'FAIL go ./internal/example TestExample (0.2s)'
    fi
    exit 1
    ;;
esac
EOF
chmod +x "$work/bin/go"
if scripts/landing-tests.sh --unit 'go ./internal/example TestExample' >"$work/output" 2>&1; then
  echo 'a failing Go unit exited 0' >&2
  exit 1
fi
expect_output "repro: ./scripts/test-go.sh --packages -count=10 -race -run '^TestExample$' ./internal/example"
expect_output "history: go tool test-history explain --test 'go ./internal/example TestExample'"
if grep -qF -- '-count=1 ' "$work/output"; then
  echo 'failing Go unit still suggested a single-run -count=1 rerun' >&2
  cat "$work/output" >&2
  exit 1
fi
if LAND_SUMMARY_KIND=cargo scripts/landing-tests.sh --unit 'cargo example --test wire' >"$work/output" 2>&1; then
  echo 'a failing cargo unit exited 0' >&2
  exit 1
fi
expect_output 'repro: (cd native && cargo test -p example --test wire)'
expect_output "history: go tool test-history explain --test 'cargo example --test wire'"
if LAND_SUMMARY_KIND=cargo scripts/landing-tests.sh --unit 'cargo rust/attnd-linked' >"$work/output" 2>&1; then
  echo 'a failing unit of the attnd-linked workspace exited 0' >&2
  exit 1
fi
expect_output 'repro: (cd rust/attnd-linked && cargo test -p example --test wire)'
if LAND_SUMMARY_KIND=cargo scripts/landing-tests.sh --unit 'cargo rust' >"$work/output" 2>&1; then
  echo 'a failing unit of the rust workspace exited 0' >&2
  exit 1
fi
expect_output 'repro: (cd rust && cargo test -p example --test wire)'

echo 'landing fast gate: OK'
