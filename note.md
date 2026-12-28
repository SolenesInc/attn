A landing now gives a batch of Go tests 10 minutes before it calls the batch hung. The 5 minutes that it had since this afternoon stopped a batch that was still passing, and with it a landing that had nothing wrong.

The limit is there for a test that waits for something that never comes. Nothing else ends such a wait, and one of them once held a landing for 20 minutes. But Go counts the time for all tests of one package in the batch together, not for each test. The old number came from batches that took up to 105 s, and the landing machine can be much slower than that when several agents build at once.

What the landing machine's records of its test runs say:

| Batch of Go tests | Time |
| --- | --- |
| Longest that passed, of 809 at commits that went through a landing | 315 s |
| Longest single test that passed, in any run | 394 s |
| Limit before | 300 s |
| Limit now | 600 s |
| Limit for CI and for runs by hand, unchanged | 1,200 s |

The price is that a test that really hangs now holds its landing for 10 minutes instead of 5. The landing still stops then, and names the test that was running.
