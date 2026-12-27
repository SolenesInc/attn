# A landing without a Rust change finds the daemon it tests with ready

The Go tests of the gate need the debug `attnd` of the landed commit. Without a Rust change that is the one of its base on `main`. When `main` had moved, the gate built it or waited for another build: 350 to 600 s, also for a landing that changed one Go test.

Each gate on Linux now starts `scripts/keep-main-attnd`. One runs per machine. It looks for a new `main` every 20 s and builds its `attnd` into the store that gates read. It runs at idle priority in a clone of its own, so no gate waits for it, and when memory runs out it is killed first. It becomes the script of the new `main` by itself, and ends when no gate ran for three hours. Its log is `~/.cache/attn/main-clone.log`.

A landing that changes an input of the daemon still builds its own. On oma the first build took 20 s, with most crates from the compile cache.
