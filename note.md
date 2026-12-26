# The Rust daemon: Notebook sync and release builds on a Mac, and steadier tests

- An outpost's Notebook syncs at once when the Rust daemon runs on a Mac. The daemon closed its copy of a connection
  before the Notebook sync program had it, and macOS then ends it.
- A release build of the Rust daemon works with the bash that macOS has.
- The test of a moved home's systemd unit skips where there is no systemd, and the bridge transport test keeps its
  socket in a folder short enough for a Mac.
- The test of a hidden turn no longer fails when it runs in the last minute of an hour, and the test of a reloaded
  remote shell waits until the app shows the new terminal.
- A test process that stages the Rust daemon stays at 2.4 GB instead of 5 to 7. Two more tests judge the Rust daemon.

No app, package or release carries the Rust daemon.
