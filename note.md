# CI runs each test of the Rust daemon once

The Rust daemon is the attnd of every build, so the jobs Daemon (1) to (4) already run its 2,582 Go tests on Linux. The job Daemons ran them again there. It is macOS's alone now, in two halves.

- Linux per commit: the Rust jobs took 77 minutes and take 21 (run 51962020728).
- `internal/bridge` and `internal/ptybackend` judge the Go code unless they get the Rust drivers, so they run in Crates, for 1 m 50 s.
- The comparison with the Go daemon runs each night and on request.
- Seven tests of module cards ran in no other job. They are named TestModules now and run in the app job.
- The step of the cargo tests has its own limit, 40 minutes on Linux and 150 on macOS. When a test hangs, the last line names it.

A Sonnet reader found one P1, a cache that was saved whole; it is repaired.

The PTY upgrade job ran two steps with bare `go test`, which builds the Go daemon. They run through `scripts/test-go.sh` now, on the debug attnd. That also ends a cold release build of 14 minutes, 11 of them attnd itself, which no cache keeps.
