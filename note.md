# 34 more Wire tests run the daemon as its own program

Wire tests drive attn's daemon from outside. Most now start it as a child process, the way a user runs it, so the same tests can later check the Rust daemon. This landing moves 34 more: 30 about mail, waits and the supervisor, and 4 about modules. What the tests assert is unchanged.

## Why the daemon changes

A test moves a stepped clock, and first waits until the daemon has nothing left to do. Work the daemon starts by itself was invisible to that wait, so a test could look too early, or pass without looking at anything. That work now holds the stepped clock until it ends:

| Work | What went wrong without the hold |
|---|---|
| From a session or seed holder change to the mail it kicks | the ring had not landed: 7 of 624 runs failed, 0 of 312 with the hold |
| The supervisor's checks at start, when switched on, and after a fact changes | with the product broken on purpose, a test still passed 19 of 20 times; now it fails 20 of 20 |
| Recovery at start | the same, 11 of 30 times; now it fails 30 of 30 |
| The check for seed files changed while the daemon was down | the second half of its test looked at nothing |

One gap was in the hand-over between two mail deliveries: the first let go of the clock before the second took hold. The one that ends now takes the next one's hold first. With 50 ms added there, four tests failed 80 of 80 before and pass 80 of 80 now.

Outside tests there is no stepped clock, and a hold does nothing.

## Checked

- The 34 tests: 15 of 15 each, and 8 of 8 each with `-race`.
- 1,409 program tests that use mail or restart the daemon: all pass.
- Three readers tried to break it. They found the supervisor and recovery gaps above, and one test that could miss a real break, which stays in process.

Seed: s-5rejhk
