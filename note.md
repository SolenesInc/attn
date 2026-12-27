CI's daemon build should take two to three minutes less, and every daemon and app test waits for it.

The job compiled the crate `attnd` from nothing in every run, even when one line had changed. It now starts from what the compiler remembered of an earlier build on `main`, the way a second build on your own machine does.

| Four cores of landing-runner, all of attn's crates compiled again | seconds |
|---|---|
| as before | 187 |
| without debug info, which was removed afterwards anyway | 175 |
| with the compiler's state of the crate `attnd` as well | 48 and 55 |

The compiler compares the content of the sources, so old code cannot stay in a build. As a second guard, the nightly full run uses no stored state.

The state takes 567 MB of the 10 GB that GitHub keeps for all our caches, and those are full. So CI saves it at most once an hour.

A second change is for the job PTY upgrade (437 s). Since the Go daemon is gone, it compiled everything the Rust test drivers depend on in every run, for most of a 270 s step. It now takes those from the cache that the job Drivers keeps.
