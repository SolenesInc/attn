The macOS nightly can run all of its daemon tests again. It had been running out of threads partway through, after which most remaining tests failed and one never returned.

Each test starts its own daemon and gives it several sockets to talk back on, such as the one for the stepped clock. A thread waits on each socket for callers. At the end of a test, closing the socket was meant to end that thread. Linux does that, but macOS refuses the call that the tests used, so every test left at least four threads behind until the process hit the system's limit.

Closing a socket now raises a flag and then calls the socket once itself. The waiting thread wakes, sees the flag and ends, on both systems. Each test also closes its clock's socket before it deletes the folder the socket is in, so that last call always gets through.

With the same 23 tests on a Mac, three at a time:

| | Before | After |
|---|---|---|
| Most threads at once, no limit set (before) or limit of 80 (after) | 133 | 37 |
| Failures when limited to 80 threads | 14 | 0 |

A test that asks the daemon something and never gets an answer now fails after 60 seconds, like every other wait in these tests, instead of holding up the whole run.

A second, rarer failure is fixed too. One test killed the daemon and then looked for a line in its log, but the daemon writes its log in the background, so a kill could lose that line. The test now looks only at what the restarted daemon logs.
