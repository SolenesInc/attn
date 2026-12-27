Code in the Rust daemon can no longer read the machine's clock or start a timer of its own by accident: Clippy refuses it before the change lands.

attn's tests step the daemon's clock instead of waiting. That only works when everything the daemon times follows the same clock. A lint kept the Go daemon to that rule, and it was deleted with the Go daemon.

| Code | Now |
| --- | --- |
| `Instant::now`, `SystemTime::now` | refused; read the daemon's clock |
| `tokio::time::sleep`, `timeout`, `interval` and their variants | refused; wait on the daemon's clock |
| A limit on a socket, a process, a file or a lock | allowed where the code says why, because stepping a clock does not move those |

Six places used the wrong clock and are repaired. The clearest is the QR code that pairs a phone. The code itself ended by the daemon's clock, but the timer that tells the Cloud Relay to close the window ran on the machine's. In normal use both move together, so nobody saw a difference. The test for it had to wait five real seconds and now takes a fraction of one.

The reasons use `#[expect]`, so one that no longer applies is refused as well. The separate `attnd-linked` workspace is not covered: `make check-rust` does not run there.
