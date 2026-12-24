# What this crate leaves out of the Go packages

Each thing that Go has and this crate has not, with what happens in its place.

## All packages

- Go's tests one by one. `internal/rustvalues` prints Go's answers to `testdata/values.json`, and Go's own tests of `internal/ptybackend` run on this crate through `examples/backend_driver.rs` (`scripts/rust-target-tests.sh`).
- The words of Go's JSON and base64 readers. The words are those of serde and the base64 crate.

## pty

- The terminal that runs inside the daemon: `Manager`, `Session`, and what reads their output (blocks, titles, signals, pictures, the wire feed). The daemon keeps its terminals in `attn-pty-host`. Only Go's test world (`internal/testworld`) uses the Go.
- `dscl` and `/etc/passwd` to find the account's shell. The system's account lookup answers for both.

- "write" in the error of a startup file that could be opened and not written. It says "open".

## ghosttyvt

- The whole package. Only `internal/pty`'s terminal inside the daemon uses it. `attn-pty-host` and the app call the C library themselves.

## ptybackend

- `sharedHostIdleTimeout`, which only Go's tests set. A host gets the usual time.
- The log line of a host that ends after its start was given up. It is asked to end, and nothing waits for it.
- An output event without data. It is dropped, because nobody can see it.
- Which of a request's own numbers an answer has to a call. A request is named by its method and a number.
- A text call that is cancelled says that it was cancelled, not that its connection was closed.
- What Go goes on doing after `Shutdown`. The streams end, and a check of a host build that still runs is given up. The build is not recorded as broken, so the next daemon checks it.
- A start of the host process without a limit. After 45 seconds the start fails, and the build is not recorded as broken.
- Calls that always run to their end. A caller that drops `spawn` midway can leave the terminal's id taken, and one that drops `upgrade_worker` leaves the host of the rehearsal running. No caller drops them.
