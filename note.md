Nightly Go formatting checks now pass on `scripts/test-history/changed_test.go`.

Commit `d5ece21224` left one map entry in `TestChangedSelectsOnlyTheTestsTheDiffTouches` misaligned by one space, which failed the "Check Go formatting" step of nightly run `52943172013` (job `163914175559`). Running `gofmt -w` on that file restores standard Go formatting with no behavior change.

The land gate let the unformatted file through because `scripts/land-gate.sh` runs `make check-go` (`staticcheck`, `testlint`, import guards, and `go vet`) without checking `gofmt`. Only `.github/workflows/nightly.yml` checks `gofmt -l .`, while `.githooks/pre-commit` formats staged Go files only when the local pre-commit hook runs.
