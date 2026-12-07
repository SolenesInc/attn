# Test history

`go tool test-history` (`testhistory/`, `scripts/test-history/`)
captures receipts (`attn.test-receipt/v1`), uploads them to the private
tailnet service `https://attn-test-history.int.caketroll.cloud`
(`SolenesInc/attn-test-history`), selects landing tests from what the service
says failed on main, and generates flake reports from CI's artifacts. The
service imports `testhistory` and applies the same rules; its README holds
the HTTP contract.

## Commands

```sh
go tool test-history sync                                     # upload local receipts
go tool test-history select                                   # preview landing selection for this checkout
go tool test-history explain --test 'go ./pkg TestName'       # failures on main, lane status and cost
scripts/ci-flake-report.sh                                    # flakes, unresolved failures and fixed waits from CI
go tool test-history replay --from <rev> --receipts <dir>     # replay selection over main history
go tool test-history spool                                    # print shared spool directory path
go tool test-history recover                                  # seal receipts from killed runs
```

- Bare `go test` and `cargo test` record nothing; `scripts/test-go.sh`,
  `scripts/landing-tests.sh`, `real-app:serial-matrix` and CI's `Native` jobs
  capture receipts automatically.
- `land` asks the service which tests failed on main. When the service does
  not answer, it runs the baseline and the tests the change touches, and
  says so; `select` and `explain` fail instead.
- `ATTN_LAND_BASELINE=1 land` skips the upload and the selection and runs the
  baseline groups in `scripts/landing-tests` alone. Use only when test
  history or selection misbehaves, never to skip a failing test.
- `ATTN_TEST_HISTORY_URL` overrides the service URL.

## Retention

Test history counts only receipts whose `Command.StartedAt` falls within
`testhistory.Window` (14 days) before main's head commit; the constant's
comment holds the measurement behind it. The service applies this to what
it holds, and `report` and `replay` apply it to the receipts under
`--receipts`. A failure nobody reruns within the window stops counting. The service deletes receipts received more than the
window and a day before main's head, and `sync` deletes this machine's
`receipts/` and `uploaded/` files last modified that long ago.
`testhistory.ClearedAfter` is a separate rule that counts main revisions, not
days.

## Provisioning the service token

`sync`, `land`, `select` and `explain` read the service token from
`${XDG_CONFIG_HOME:-~/.config}/attn-test-history/token`. Its copy of record
is in Proton Pass (Personal vault, `attn-test-history ingestion`):

```sh
dir="${XDG_CONFIG_HOME:-$HOME/.config}/attn-test-history"
mkdir -p "$dir"
(umask 077; pass-cli item view --vault-name Personal \
  --item-title 'attn-test-history ingestion' --field password > "$dir/token")
```

## Traps

- **Tests Go's cache cannot invalidate:** `scripts/landing-tests.sh` allows Go
  test caching across worktrees. Any test whose inputs live outside its Go
  package (such as building another binary or talking to an external server)
  must be listed in `scripts/landing-tests.sh` so it runs with `-count=1`.
- **Schema changes:** `testhistory/receipt.go` owns the schema. If you
  change a field's meaning, bump the schema version. After a Go or Cargo runner
  upgrade, regenerate fixture output with
  `testhistory/testdata/regenerate.sh`.
- **Lane clearing:** Only fresh (non-cached) passes in the failing lane clear a
  failure (`testhistory.ClearedAfter = 30`, within the window in Retention). Selection ignores other-OS lanes
  (and macOS scenario failures, since landings run scenarios on Linux).
