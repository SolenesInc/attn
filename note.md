# A cancelled program on a Mac no longer leaves a process running

When attn cancelled a guard, script or helper, a process that was being started at that moment could survive on macOS. attn now kills the group until it is empty, for at most a second.

- On a Mac, the guard's test found a survivor in 22 of 960 runs before, and in 0 of 960 now.
- That test used to wait 1,000 seconds and pass when a process survived. It now fails after 2 seconds.
- Mac test run by name: a_cancelled_guard_says_why_and_ends_what_it_started. The full Mac list was left out, as the user decided.
