#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
check="$root/scripts/check-no-new-go"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-no-new-go.XXXXXX")"
trap 'rm -rf "$work"' EXIT

fail() { echo "check-no-new-go test: $1" >&2; cat "$work/said" >&2; exit 1; }
commit() { git add -A && git commit -qm "$1"; }

mkdir "$work/repo"
cd "$work/repo"
git init -q -b main
git config user.name test
git config user.email test@example.invalid
mkdir -p internal/daemon internal/garden cmd/attnd
printf 'package daemon\n\nfunc TestOld(t *testing.T) {}\n' >internal/daemon/old_test.go
commit base
git checkout -qb change

git mv internal/daemon/old_test.go internal/daemon/moved_test.go
printf 'package garden\n\nfunc TestElsewhere(t *testing.T) {}\n' >internal/garden/new_test.go
commit 'Move a daemon test and add a test of another package'
"$check" main >"$work/said" 2>&1 || fail 'refused a moved test or a test of another package'

printf 'package main\n\nfunc TestNew(t *testing.T) {}\n' >cmd/attnd/new_test.go
commit 'Add a daemon test'
if "$check" main >"$work/said" 2>&1; then fail 'accepted a new Go test of the daemon'; fi
for said in './cmd/attnd TestNew' 'rust/attn-testworld' 'Go-Test-Added: '; do
  grep -qF -- "$said" "$work/said" || fail "does not say $said"
done

git commit -q --amend -m 'Add a daemon test' -m 'Go-Test-Added:'
if "$check" main >"$work/said" 2>&1; then fail 'accepted a Go-Test-Added line without a reason'; fi
git commit -q --amend -m 'Add a daemon test' -m 'Go-Test-Added: two connected homes'
"$check" main >"$work/said" 2>&1 || fail 'refused a test whose commit says what the Rust kit lacks'

git checkout -qB change main
mkdir -p cmd/tool internal/garden/testdata/example
printf 'package main\n\nfunc main() { println("a tool that prints one line") }\n' >cmd/tool/main.go
commit 'A tool'
git branch -f main change
git mv cmd/tool scripts-tool
printf 'package main\n' >internal/garden/testdata/example/main.go
printf 'package main\n\nfunc TestTool(t *testing.T) {}\n' >internal/garden/main_test.go
commit 'Move a tool and add Go that is no program'
"$check" main >"$work/said" 2>&1 || fail 'refused a moved program, a fixture or a test'

printf 'package main\n\nfunc helper() {}\n' >scripts-tool/helper.go
commit 'Add a file to a program'
"$check" main >"$work/said" 2>&1 || fail 'refused a new file of an existing program'

mkdir cmd/second
printf 'package main\n\nimport "os"\n\nfunc main() { os.Exit(len(os.Args)) }\n' >cmd/second/main.go
commit 'Add a second program'
if "$check" main >"$work/said" 2>&1; then fail 'accepted a new Go program'; fi
for said in '  cmd/second' 'blood/<name>/' 'Go-Program-Added: '; do
  grep -qF -- "$said" "$work/said" || fail "does not say $said"
done
! grep -qF 'scripts-tool' "$work/said" || fail 'names the moved program'

git commit -q --amend -m 'Add a second program' -m 'Go-Program-Added:'
if "$check" main >"$work/said" 2>&1; then fail 'accepted a Go-Program-Added line without a reason'; fi
git commit -q --amend -m 'Add a second program' -m 'Go-Program-Added: Blood has no cgo'
"$check" main >"$work/said" 2>&1 || fail 'refused a program whose commit says what Blood lacks'
echo "check-no-new-go: all cases passed"
