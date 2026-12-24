# What attn-rt leaves out of stepclock and pausepoint

Each thing that Go has and `attn-rt` has not, with what happens in its place. A list for the other packages of this crate is with the code of each.

## stepclock

- `hub.go`, `New`, `AwaitIdle`, `Armings` and what else drives a clock from a test in the same process. The Go tests drive the Rust daemon through the clock's socket. A Rust test does the same (`tests/stepped.rs`).
- The package's own `NewTimer`, `AfterFunc` and `Receipt`. Code holds `clock::process()`.
- `HoldUnder` and `LetGo` as functions to call again. `hold_under` and `let_go` answer with a value that ends the hold, or takes it again, when it is dropped, so a cancelled future does both.

## pausepoint

- The names of the points. The code that has a point writes its name, as in `rust/attnd/src/pausepoints.rs`.
- Points that a test in the same process waits at. The tests of the Rust daemon use the socket.
