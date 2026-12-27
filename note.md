Landings that change the app or the daemon wait less: `make check-native` and `make check-rust` now run beside the landing tests, not before them.

Before, the tests waited for them: a median of 90 s for the app (oma) and 160 s (oma) to 336 s (ai-sandbox) for the daemon, in the gates of 24 to 27 December. Both checks build in clones of their own, so the tests do not need them first.

A failed check still fails the landing. It is reported when the tests have ended. In those 41 gates neither check was the step that failed.

With less than 24 GB of memory free the Rust builds take turns, as before, so there this saves nothing.
