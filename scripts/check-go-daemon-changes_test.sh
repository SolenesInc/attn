#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/attn-check-go-daemon-changes-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT

fail() {
  echo "check-go-daemon-changes_test: $1" >&2
  cat "$work/out" >&2
  exit 1
}

mkdir "$work/repo"
cd "$work/repo"
git init -q
git config user.name Test
git config user.email test@example.invalid
git config core.hooksPath /dev/null
mkdir -p rust/attnd/src
echo base >rust/attnd/src/launch.rs
git add .
git commit -qm base
base="$(git rev-parse HEAD)"

landing() {
  git checkout -q --detach "$base"
  git clean -qfd
  local file
  for file in "$@"; do echo change >>"$file"; done
  git add .
  git commit -qm change
  bash "$root/scripts/check-go-daemon-changes" "$base" >"$work/out" 2>&1
}
accepts() { landing "$@" || fail "refused a landing of $*"; }

refuses_migration() {
  local file="$1" text="$2" named="$3"
  git checkout -q --detach "$base"
  git clean -qfd
  mkdir -p "$(dirname "$file")"
  printf '%s\n' "$text" >>"$file"
  echo change >>rust/attnd/src/launch.rs
  git add .
  git commit -qm migration
  if bash "$root/scripts/check-go-daemon-changes" "$base" >"$work/out" 2>&1; then fail "accepted a migration in $file"; fi
  grep -qF 'No migration lands until the Go daemon is deleted' "$work/out" || fail "refused $file for another reason"
  grep -qF -- "  $named" "$work/out" || fail "the refusal does not name $named"
}
git checkout -q --detach "$base"
git clean -qfd
mkdir -p internal/store/migrations rust/attn-schema/src/migrations rust/attn-harness/src/chatlog
echo 'SELECT 1;' >internal/store/migrations/1798000000000001_known.sql
printf 'AuxMigration {\n    version: 1,\n}\n' >rust/attn-schema/src/machine_db.rs
printf '    1798000000000002 "known",\n' >rust/attn-harness/src/chatlog/migrate.rs
git add .
git commit -qm 'known migrations'
base="$(git rev-parse HEAD)"
accepts rust/attn-schema/src/machine_db.rs
accepts rust/attn-harness/src/chatlog/migrate.rs
refuses_migration internal/store/migrations/1798000000000003_new.sql 'SELECT 1;' internal/store/migrations/1798000000000003_new.sql
refuses_migration internal/chatlog/migrations/1798000000000003_new.sql 'SELECT 1;' internal/chatlog/migrations/1798000000000003_new.sql
refuses_migration internal/store/migration_1798000000000003_new.go '		version: 1798000000000003,' internal/store/migration_1798000000000003_new.go
refuses_migration rust/attn-schema/src/migrations/timestamped.rs '        version: 1798000000000003,' rust/attn-schema/src/migrations/timestamped.rs
refuses_migration rust/attn-schema/src/machine_db.rs '    version: 2,' 'rust/attn-schema/src/machine_db.rs:version: 2'
refuses_migration rust/attn-harness/src/chatlog/migrate.rs '    1798000000000003 "new",' rust/attn-harness/src/chatlog/migrate.rs

if bash "$root/scripts/check-go-daemon-changes" 0000000000000000000000000000000000000000 >"$work/out" 2>&1; then
  fail 'accepted a base commit that does not exist'
fi
echo "check-go-daemon-changes_test: ok"
