# Testing

Committed tests guard **promises**: behavior relied on by users, the agents
attn runs, clients, or a later version reading today's data (protocol,
durability, CLI, screen, start-cost performance, and specified logic). Commit a
test only when failure is **silent or lasting** (data loss, cross-profile leak,
lost user input, hung recovery, or a broken protocol or CLI contract). Skip
permanent tests for cosmetic layout or wraps, exact wording or tooltips,
animation timing, and click aliases of tested shortcuts. Check throwaway work by
running it; keep scratch tests out of commits.

See `.agents/skills/write-test/SKILL.md` for harness entry points and gotchas.

## Depend only on promises

A committed test depends only on promises, never internals. If rewriting the
code with the same behavior would break the test, delete or replace the test
rather than repairing it.

When a promise cannot be reached from outside, extend the harness (`testworld`,
`fakeagent`, `attn-testkit`, the real-app harness) with something that models
the outside world (agent, user, clock, network), never something that sets
attn's internal state.

There are two exceptions. `internal/pausepoint` (`pausepoint.At(name)` for a
moment, `pausepoint.Done(name, err)` for a completed step) and `ATTN_CRASH_AT`
reach a point between two steps of one operation. `internal/faultpoint`
(`Stack.Refuse(name)`) switches a named storage failure on and off while the
daemon runs.

For pause points:

- Arm only points that at least one run reaches (unreached points fail cleanup).
- To fault an operation at a point, hold the operation at its own point, arm the
  fault, then release—never rely on holding an unrelated step like a fake agent
  boot.

## Kinds of test

Pick the **first** kind in this order that can observe the promise. Fake nothing
beyond what the kind allows.

| Order | Kind | Enters / observes | Faked | Budget |
| --- | --- | --- | --- | --- |
| 1 | **Kernel** | One pure function with a domain spec. Write a table, corpus, or `rapid` property (never one hand-picked example). Migration tests follow the rolling upgrade floor in [Database migrations](db-migrations.md). | Nothing. | Milliseconds |
| 2 | **Wire** (default for stateful behavior) | Protocol from one side (real daemon + test client, or real app on windowless Rune `Runtime` + scripted daemon). | Agent binaries, external services, clock, network. | Well under 1 s |
| 3 | **Stack** | CLI or protocol across real processes (daemon, PTY host/workers, CLI, headless app via `Stack.StartNativeApp`). Use only for crash, restart, multi-machine, or real-process boundaries. | Agent binaries, external services, clock. | A few seconds |
| 4 | **Scenario** | Native input on the packaged app; observes screen, protocol, or CLI (never the DB). Use only for real pixels, OS windowing, embedded browser, global shortcuts, idle CPU, or self-update. | Agent binaries, external services, clock. | CI (run locally to develop/repro) |

For a bug fix that guards a silent or lasting failure class, extend an existing
flow test at the first kind that reproduces what the user saw, or add a
structural lint (`testlint`, `check-migrations`). Do not commit a
standalone test for a one-off copy, cosmetic, or type-checked defect.

### Scenario

Packaged-app scenarios live in `app/scripts/real-app-harness/` (see
[its AGENTS.md](../../app/scripts/real-app-harness/AGENTS.md)) and run under
Xvfb in CI. Verdicts come from the screen, the protocol, or the CLI, never from
the daemon's database.

### SDK parity

The ports of the Claude Agent SDK, in Rust and in Go, are tested against the
genuine SDK and recordings of it; see [SDK parity](sdk-parity.md) for the tiers,
the port each check judges, the channels and the scenario vocabulary.

## Time

No test sleeps or polls (`make lint-go`, `native/clippy.toml`, and `make lint-js`
enforce this automatically). Move a clock (`synctest` for code the test calls
directly, stepped clocks, injected Rust clock, `stepClock` in scenarios) or
await a real signal.
Kernel socket deadlines, OS file events, syncthing timers, and the Rust shared
PTY host keep real time.

## Running Go tests

Always use `./scripts/test-go.sh --packages -run TestName ./pkg` rather than
bare `go test` (it provisions `libghostty-vt` and Rust binaries from the build
store, sets `CGO_CFLAGS`, isolates the data dir, and records receipts per
[Test history](test-history.md)).

- Before running bare `go` commands in a fresh checkout, run
  `./scripts/build-libghostty-vt.sh` and `./scripts/build-attnd-linked.sh`.

## Cargo features

Crates in `native/` and in `rust/` build with their whole workspace's features,
so Cargo compiles each dependency once. When a new crate or dependency fails
`scripts/cargo-feature-drift`, name the features it lists in the workspace's
`attn-features` manifest (`native/crates/attn-features`,
`rust/attn-features`), and make a new crate depend on `attn-features` or on a
crate that does. The crates that the script exempts stay without it.

## Running Rust tests

Tests in the crates under `rust/attnd-linked` run in the landing group
`attnd-linked` and in CI's `Native` jobs on Linux and macOS. By hand:
`scripts/landing-tests.sh attnd-linked`.

The `rust/` workspace holds the daemon that `make build`, apps, outposts and
releases carry.
For a change to the workspace, or to a file outside it that a crate reads, the
landing gate runs:

- `make check-rust`, which compiles every crate and all of its tests
- the tests of each crate that the change touches, and of each crate whose Rust
  code names a changed file or its folder. So write the path in the code of the
  crate that reads the file, such as `"../../internal/modules/builtin"`
- each test of another crate that failed on `main` and has not cleared
- the tests of every crate, when the change replaces or removes a dependency in
  `rust/Cargo.lock`

For a change to `native/` the gate runs `make check-native`, which compiles the
whole app and all of its tests. It chooses the tests of the app's crates by the
same rules, also for a file outside `native/` that the app reads, but adds no
test of another app crate that failed on `main`.

The Go tests need the debug `attnd` of the landed commit. On Linux a gate that
passed starts `scripts/build-main-attnd`, which waits for the push, builds the one
of the new `main` once in the background and ends. So the next landing without a
change to the daemon finds it ready. A new worktree starts it too when `main` has
moved, because it also puts the crates of `main`, the app's included, where
`cargo` in a new worktree finds them (`rust/.mbx.toml`, `native/.mbx.toml`). Its log is `~/.cache/attn/main-clone.log`.

CI's `Rust` jobs run every crate's tests: on Linux after the landing, and on macOS
each night and for a release. Its `Native` jobs run every test of the app after
the landing. No agent starts these lists by hand, as `AGENTS.md` says.

The Go tests also judge the Rust daemon. CI's `Daemon` jobs run them on Linux, and
`scripts/rust-target-tests.sh` runs its list of them on macOS. A CI run compiles the
debug `attnd` once for each system, in the job `Daemon build`, and every other job
that drives it takes that one.

The landing gate runs on Linux only, and that is enough to land a change to
`rust/`. Start no full macOS list for a single change: it takes over an hour of a
Mac. When the change touches code that only a Mac runs, run the tests of that
part there, by name, and name them in the landing note:

```sh
(cd rust && cargo test --locked -p <crate> <test>)
./scripts/test-go.sh --packages -run '^TestName$' ./internal/daemon
```
