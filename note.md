The Go port of the Claude Agent SDK now ends the CLI's stdin the way the SDK does, so a CLI that attn stops at once always sees stdin end before SIGTERM. This also fixes the intermittent `TestInForceScenariosReplayOutOfProcess` failure on main ("want stdin_end, got signal SIGTERM").

The CLI's stdin was a pipe. Closing a pipe ends it only when nobody holds a copy, and any child attn is starting at that moment holds one until it execs. Stdin is now a socket pair that attn shuts down, as Node.js does for the SDK, and a shutdown reaches the CLI whoever holds a copy.
