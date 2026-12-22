# settle() waits for what the fake PTY host sent

Wire tests that run the daemon as a program could read a session before the daemon had applied the fake terminal's last event. `w.settle()` now waits for that, so the per-test waits added for two of these flakes are gone.

**Production code touched, each one nil check when no step clock runs:**
- `handlePtyInput` and a terminal's exit hold the clock while they are applied.
- The shared host monitor sends a receipt for each event it has handled.
- The session resolver's wake carries a hold from a change of evidence to the end of the pass that reads it.

**Evidence**
- Five affected tests without their own waits, `-race`, 80 runs each: 71 of 400 failed before, 0 of 400 now.
- The 54 terminal tests that run as programs, `-race`, 5 runs each: 270 of 270 passed.
- The daemon's watch delayed by 300 ms: 50 of 50 passed.

**Not covered:** prompts the fake Claude's mod delivers over HTTP. The authorization test keeps its own wait for those.
