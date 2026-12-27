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
echo "check-no-new-go: all cases passed"
