# Waiting agents cost the Rust daemon no more CPU than the Go one

- With 20 agents that wait for their first transcript, the Rust daemon took 466 ms of CPU a second. It takes 4.8 now, and the Go daemon 7.3 to 8.4.
- SQLite in the Rust daemon is built as it is in the Go daemon: without counted memory and without STAT4. A build without the two flags is refused.
- The daemon no longer asks the database for the kind of a session that has no id.

# Tests see a tile's changed file in time

- The Rust daemon looks at the files of document tiles inside the timer's callback, as Go does. The test's clock waits for it now, so a review test no longer fails on a busy Mac.

# The landing gate checks a change of Cargo's settings

- A landing that changes only `rust/.cargo/config.toml` runs the Rust checks.

All of this is in the Rust daemon, which no app, outpost or release carries yet.
