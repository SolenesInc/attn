The gate runs the app's test programs beside each other, as it does for the daemon's, and no longer builds two examples that no test starts.

The 39 programs of `native/` ran one after another. The wire suite takes three quarters of the time; the others add 11 to 27 s, up to 44 s on a busy machine.

Checked on ai-sandbox with the real app and a filter that leaves one test: the same 40 program runs with the same results as one after another, and all ten doc test runs. A Luau test that allows 50 ms of wall time passed 200 of 200 runs with 36 busy processes on 12 threads. Clippy still checks the examples.
