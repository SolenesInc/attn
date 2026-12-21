# Bridges run on the Rust transport

Every bridge between a home and an outpost now speaks TLS 1.3 from attn's own Rust crate inside the ssh pipe, instead of a second SSH connection inside it. Your `ssh` still installs, starts and carries every bridge.

What changes for you: a new bridge comes up about four round trips sooner. On an emulated link with a 400 ms round trip it connected in 1.48 s, down from 2.93 s. Typing delay and transfer speed are not meant to change.

SSH stays inside the pipe for one job for about a month: the hello with a machine still on an older build, so that machine is told to update, or updated, as today.

There is no setting. The way back is to revert this one commit and reinstall on each machine. Plan: `s-gzcmj7`, seed: `s-ttd3eg`.
