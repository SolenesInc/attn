Landings of the app no longer compile it from nothing in each new worktree.

`make check-native` and the tests of `native/` now run in clones that stay on the machine (`gate-clone-app-clippy`, `gate-clone-app-tests`), as `rust/` has done since 0701bbb5df. The changed wire tests that run acting as Linux are now part of the landing tests, so they use the suite that is already built.

Measured on ai-sandbox on 27 December, load 8 to 9, in a worktree made a minute before:

| Step | Clone empty (as in a new worktree) | Clone used before, nothing changed |
| --- | --- | --- |
| `make check-native` | 114 s | 24 s |
| build of the app's tests | 195 s | 3 s |
| one changed wire test file as Linux, with its build | - | 9 s |

What an app landing recompiles is what changed since the last gate on that machine. Replays of real app commits on attn-linux (12 threads, idle, plain Cargo): one landing on, clippy took 13, 36 and 16 s and the test build 43, 90 and 55 s; from nothing they took 159 and 305 s.

No test was removed or changed. A landing whose changed wire tests did not run as Linux now fails.
