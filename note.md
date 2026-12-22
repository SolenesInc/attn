On a busy machine, opening a terminal or starting an agent could fail with "spawn already in progress". attn gave the PTY host 5 s to start a terminal, took a slower host for one that had gone away, and asked for the same terminal again while the first start was still running.

attn now asks once and waits for the host's answer. Closing the session still ends the wait at once, and a host that goes away is still replaced.

- New test for a start slower than the limit, with `-race`: 10 of 10 runs failed on main, 0 of 10 failed with the fix. A second test cancels a start that the host still holds.
- Review: two independent readers. One found that the first version ignored a cancel, so closing the session would have hung behind a stuck host. That is fixed here. The test review had no findings.
- Not reproduced end to end: `TestOutpostCopyFollowsTheHomeForItsTerminalsOnly` failed this way once in a landing gate, and never in 10 runs on main.
