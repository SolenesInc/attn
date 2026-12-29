# Test history

`go tool test-history` (`testhistory/`, `scripts/test-history/`) captures test
receipts (`attn.test-receipt/v1`) and selects landing tests from main failures. Run
`go tool test-history --help` for commands, `ATTN_TEST_HISTORY_URL`, and
fallback behavior; retention constants (`Window`, `ClearedAfter`) live in
`testhistory/select.go`.

The receipts go to the private tailnet service
`https://attn-test-history.int.caketroll.cloud` (`SolenesInc/attn-test-history`).
On a development machine `runlog` from shell-config uploads them, within a minute.
The service collects CI's from GitHub. Its page shows CI times at `/ci`, and at `/flaky`
which tests on `main` are flaky, by the rules in `testhistory/flakes.go` and `testhistory/waits.go`.

- Bare `go test` and `cargo test` record nothing; `scripts/test-go.sh`,
  `scripts/landing-tests.sh`, `real-app:serial-matrix`, and CI's `Native` and
  `Rust` jobs capture receipts automatically. Go tests run on the Rust `attnd`
  record nothing, so the Go results in the history are all the Go `attnd`'s.
- A failure under the race detector chooses no landing test, because landings run
  without it. Most come from agents that repeat a test with `-race` on a commit
  of `main`. `explain` still lists them.
- A Go test, or a test of `rust/attn-testworld`, that failed on `main` joins the
  next landings until it clears, except those that change only the app. A test of
  another crate never joins for that reason: a landing runs the tests of the
  crates it changes, and `main` runs every crate's.
- `ATTN_LAND_BASELINE=1 land` skips selection and runs only the
  baseline groups in `scripts/landing-tests`. Use only when test history or
  selection misbehaves, never to skip a failing test.

## Provisioning the service token

`land`, `select`, and `explain`, and `runlog`, read the token from
`${XDG_CONFIG_HOME:-~/.config}/attn-test-history/token`. Copy of record: Proton
Pass (Personal vault, `attn-test-history ingestion`):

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
- **Schema changes:** `testhistory/receipt.go` owns the schema. Bump the schema
  version when changing a field's meaning. After a Go or Cargo runner upgrade,
  regenerate fixtures with `testhistory/testdata/regenerate.sh`.
