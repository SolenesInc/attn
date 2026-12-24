attn's Rust daemon base is now on main, unshipped. It lives in the `rust/` workspace (`rust/attn-rt`, `rust/attnd`). It runs the event log, the document store and command registration that the conversion to Rust builds on. No app, package or release can carry it: wherever a daemon is packed, `scripts/check-attnd-is-go.sh` reads the binary's Go build info and refuses anything but the Go `attnd`.

```mermaid
flowchart LR
  L[landing touches rust/, cli/protocol or a schema] --> G[gate: rustfmt, clippy, cargo test of rust/]
  M[CI on main] --> RL[Rust job, Linux]
  M --> RM[Rust job, macOS]
  RL --> T[cargo test, each crate alone, 46 Go tests on the Rust attnd, Go and Rust daemons compared on made-up data, glibc 2.28 build starts on Debian 10]
  RM --> TM[cargo test, 46 Go tests on the Rust attnd]
```

The landing gate tests the whole `rust/` workspace when a landing touches it, because every crate is `attn-rt` or uses it: about 31 s warm. CI's new Rust jobs run beside the Native jobs, which take longer (14 min on Linux, 24 min on macOS), so they add no wall time, about 10 runner-minutes on Linux and 9 on macOS. The Go tests that run on the Rust `attnd` keep their results out of the test history, which holds only the Go `attnd`'s.

The Rust daemon refuses to start on any folder where an attn instance keeps its data, `~/.attn` and `~/.attn-*`. Its tests prove that on Linux and macOS, and CI also checks it on Debian 10.
