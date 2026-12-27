# The test backend's errors can be told apart again

`TestTerminalRemovalCanRaceItsExitCleanup` failed on `main` because `errors.Is` no longer recognised "session not found" from the Rust PTY backend. The deletion of the Go daemon had removed the `Unwrap` of the test's error type: `errors.Is` calls it without naming it, so it looked unused. It is back. Only test code changes.
