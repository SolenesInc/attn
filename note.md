# The Go tests get their `attn` in seconds

A landing that changes the command line program no longer waits 80 to 101 seconds for an optimized build of it. The Go tests start `attn` thousands of times but do not need a fast one, so they now get a debug build, as they already do for the daemon `attnd`.

| Build of `attn` on ai-sandbox | Time |
|---|---|
| release, after any change in `cli/` (three landings of 27 December) | 80 to 101 s |
| debug, from an empty build folder | 21 s |
| debug, after touching one file | 1 s |

The release build optimizes the whole program as one unit and keeps nothing for the next time. The debug build keeps its compiled parts in the machine's clone for landings, so the next landing compiles only what changed.

What people install does not change. `make build`, installs, releases and the programs for other machines name no form, and then the build store builds release. The two forms have separate entries in the store, so neither can stand in for the other. `ATTN_RUST_CLI_PROFILE` chooses the form.

On CI the jobs that run the Go tests take the debug build too. The PTY upgrade job keeps release, because it builds the `attn` that it updates to.
