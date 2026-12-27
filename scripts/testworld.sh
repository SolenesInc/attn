#!/usr/bin/env bash
# Runs tests of rust/attn-testworld against the daemon of this checkout. The arguments go to the test program: names or
# parts of names of tests. With --exact, each must be a whole name, such as snooze::a_pending_snooze_outlives_a_restart.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
if [ "$#" -eq 0 ]; then
  scripts/refuse-full-list "scripts/testworld.sh" "scripts/testworld.sh <test name>"
fi
source scripts/lib/testworld-programs.sh
provide_testworld_programs
cd rust
exec go tool test-history capture cargo -- --locked --no-fail-fast -p attn-testworld --test wire -- "$@"
