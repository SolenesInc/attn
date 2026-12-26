# Module tests wait for the program after a restart

Four tests in `internal/daemon` restart the home and then send to a module's program. The home answers its clients before it has started that program again, so the send could come first and fail with `program adapter of mail, which runs command send, is not running`.

Each test now waits until a connected app is told that the program has started, with one shared helper, `awaitConnectedProgramStarted`. It takes the state from the app's own module list or from the event that follows, with no sleep, polling or longer timeout. No daemon code changes.

With the start held back, the two command tests failed without the wait on both the Go and the Rust daemon, and all four pass with it.
