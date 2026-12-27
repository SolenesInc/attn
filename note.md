# New tests of the daemon are written in Rust

attn's daemon is a Rust program, but every test that starts it was written in Go. New ones can now be written in Rust, and the landing gate refuses a new Go one. The Go tests that exist stay until a change needs to edit one.

A test starts a real daemon in a folder of its own and stands around it as the outside world does: as the app, as the command line, as an agent in a terminal, and as the clock.

```mermaid
flowchart LR
  T[A test in Rust] --> A[App's WebSocket]
  T --> C[Command line's socket]
  T --> K[Clock the test moves by hand]
  T --> F[Stand-in agents and terminals]
  A --> D[The real daemon]
  C --> D
  K --> D
  F --> D
```

The test never waits for real time. To see a snooze end, it moves the clock to the deadline and waits for the daemon's own message. It can also stop the daemon between two steps, refuse a write to its storage, or crash it at a named moment.

The first five tests cover snoozing. They replace five Go tests. Before those were deleted, four bugs were planted in the daemon by hand, and for each one the Rust tests failed exactly where the Go tests did.

**What a landing does.** It picks these tests one by one, as it does Go tests: those it changes, those listed for the files it touches, and those that failed on `main` lately. With everything already built they took 13 seconds.

**When Go is still right.** If the Rust kit lacks something that a test needs, add it to the kit. If that is too much for one landing, a line in the commit message lets the Go test through:

```
Go-Test-Added: two connected homes
```

A change that would edit the steps of a Go test moves that test to Rust instead. `docs/internal/testing.md` has the rule.
