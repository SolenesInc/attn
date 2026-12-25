# The Rust daemon asks a Mac for the login shell as the Go daemon does

On a Mac, the Rust daemon now asks `dscl` for the user's login shell first, as the Go daemon does. It read the C library before. The two agree for an account of the machine, so nothing changes for a user. The Rust daemon is in no release.

It matters for the tests: they put their own `dscl` on the PATH to choose the shell. The Rust daemon did not ask it, so the Rust job on a Mac was red in `TestAFailureShownBeforeARestartClearsWhenTheNewDaemonsCaptureSucceeds`.

| On a Mac | Before | Now |
|---|---|---|
| Asked first | C library | `dscl` |
| Then | `SHELL` | C library, then `SHELL` |

The Mac run of this commit is the proof. The gate runs on Linux, where the order did not change.
