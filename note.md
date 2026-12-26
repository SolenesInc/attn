# The Rust daemon: a module folder written again while its module restarts

- On a Mac, a module removed and written again at once could start from a half-written folder. The daemon now skips a
  late report of a folder it stopped watching. Two restart tests failed for it about one run in six.
- A client that stops sending while the daemon still owes it messages gets a close frame, as with the Go daemon.
- The test of a reloaded shell on an outpost waits until the ended terminal is gone.

No app, package or release carries the Rust daemon.
