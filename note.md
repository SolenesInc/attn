# Give every feature of the Rust daemon its own directory and registration

**What works differently now.** Nothing in attn as installed: the Rust daemon in `rust/attnd` is in no app, package or release. For whoever converts the daemon, each feature is one directory of `rust/attnd/src/`, and it registers its own commands, steps, jobs, projections and settings in one function.

**Why.** The Rust daemon kept every command, start step and projection in a few shared lists. Several people convert features at the same time, and each would have edited the same lines.

**How.** `daemon/features.rs` holds one `Features`, and `all()` names each feature once. What Go does and Rust does not yet stands in the feature's `unconverted.rs` and refuses by name. A command, step, job or setting that is in neither place, or in both, stops the build's tests and the start of the daemon. `daemon/steps.rs` keeps Go's order of start, recovery and becoming the home, so no feature decides it.

```mermaid
flowchart LR
  subgraph feature["src/<feature>/"]
    converted["one file per Go file"]
    unconverted["unconverted.rs: refuses by name"]
    awaited["awaited.rs: called by others already"]
  end
  converted --> register["register(f)"]
  unconverted --> register
  register --> features["daemon/features.rs"]
  steps["daemon/steps.rs: Go's order"] --> daemon["Daemon"]
  features --> daemon
```

The notifications and the task list (`src/home/`) are converted whole, as the example to copy. Commands of the catalog now run on the Rust daemon, with Go's rules for whose session and profile a command speaks for. The unix socket listens before recovery begins, as in Go, so a command sent early waits instead of failing.

**Generated.** `cli/protocol/src/placements.rs` says on which machine each command runs; `make check-types` keeps it current.

**Checks.** The Go tests listed in `scripts/rust-target-tests` pass against the Rust daemon, now with `TestPeriodicDutiesStayOutOfTheTaskListAndNeverTellTheAppTheyRan`.
