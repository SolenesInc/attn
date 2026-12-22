What the daemon stores now carries the time of the daemon's own clock.

The store, the GitHub client and the empty-desktop timer read the machine's time directly. A test that moves the daemon's clock therefore saw snoozes, stale lists, backups, the GitHub rate limit and desktop removal stay on real time, and such tests had to run the daemon inside the test process. They now read `d.clock.Wall()` or `stepclock.Process().Wall()`. Ten Wire tests that depend on this run the daemon as a program.

**Nothing changes for a user:** without a test clock, `Wall()` is `time.Now()`.

**Still on real time:** measured durations, logs, socket deadlines, migrations and `module_*.go`. A new lint rule refuses `time.Now()` passed straight to a store call; it does not see through a variable or `.UTC()`.

Checked: the converted tests pass 288 of 288 under `-race`. Snoozes, desktop removal and the GitHub rate limit each fail a test when put back on real time. No test notices real time in the name of a snapshot taken before a migration, or in the default time of a bus event. An independent reader found no open P0 or P1.
