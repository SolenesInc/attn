# Test history

`go tool test-history` (`testhistory/`, `scripts/test-history/`) captures test
receipts (`attn.test-receipt/v1`), summarizes them, and explains a unit's main
failure history. Run `go tool test-history --help` for commands and
`ATTN_TEST_HISTORY_URL`; the retention window (`Window`) lives in
`testhistory/health.go`.

The receipts go to the private tailnet service
`https://attn-test-history.int.caketroll.cloud` (`SolenesInc/attn-test-history`).
On a development machine `runlog` from shell-config uploads them, within a minute.
The service collects CI's from GitHub. Its page shows CI times at `/ci`, and at `/flaky`
which tests on `main` are flaky, by the rules in `testhistory/flakes.go` and `testhistory/waits.go`.

- Bare `go test` and `cargo test` record nothing; `scripts/test-go.sh`,
  `scripts/landing-tests.sh`, `real-app:serial-matrix`, and CI's `Native` and
  `Rust` jobs capture receipts automatically.

## Provisioning the service token

`explain` and `runlog` read the token from
`${XDG_CONFIG_HOME:-~/.config}/attn-test-history/token`. Copy of record: Proton
Pass (Personal vault, `attn-test-history ingestion`):

```sh
dir="${XDG_CONFIG_HOME:-$HOME/.config}/attn-test-history"
mkdir -p "$dir"
(umask 077; pass-cli item view --vault-name Personal \
  --item-title 'attn-test-history ingestion' --field password > "$dir/token")
```

## Traps

- **Cached Go passes:** `scripts/test-go.sh` allows Go test caching across
  worktrees, and `testhistory/health.go` ignores cached passes when tracking
  failures on `main`. Pass `-count=1` to `scripts/test-go.sh --packages` when a
  test depends on inputs outside its Go package (such as an external server) or
  when you need an uncached run.
- **Schema changes:** `testhistory/receipt.go` owns the schema. Bump the schema
  version when changing a field's meaning. After a Go or Cargo runner upgrade,
  regenerate fixtures with `testhistory/testdata/regenerate.sh`.
