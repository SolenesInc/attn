The test that compares the Rust daemon's text rules with Go's works on Linux CI again.

The test reads the error texts, such as "no such file or directory", from Go's own source folder. It used to ask the running test binary where that folder is. CI builds its tests with `-trimpath`, which leaves that path out of the binary, so the test looked for `src/syscall/zerrors_linux_amd64.go` in its own folder and failed.

The test passes on a machine that gets Go from `mise`, because `mise` sets `GOROOT` each time it starts `go`, and the test binary reads the folder from there. Landing checks run on such a machine cannot see the failure. CI has no `mise`, so nothing sets `GOROOT` there.

The test now runs `go env GOROOT`. `go test` puts its own `go` first on the path, so the answer is always the toolchain that runs the test. Nothing in attn itself changes.
