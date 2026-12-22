Every Wire test but two now runs the daemon as a program.

A Wire test drives the daemon as the app does. 87 of the 89 that still ran it inside the test process now run it as a program, or are replaced or deleted. The two left are about an agent whose old process exits late, and wait for a change of their own.

**In the product**, for tests only:
- `ATTN_HARNESS_WS_PING_INTERVAL` and `ATTN_HARNESS_WS_PING_TIMEOUT` set the WebSocket ping. They only work in a test's data folder. Three fields that only tests set are gone.
- A pause point says when a client's command waits for room among its answers.
- The rule that keeps a test instance's notebook inside its data folder moved to `notebook.InstanceRoot`.

**Replaced or changed:**
- The default notebook and Codex socket path tests are now table tests of `notebook.InstanceRoot` and `unixsock`.
- The test of a plugin that stops reading its socket now makes a real call that times out.
- The tests of slow clients fill a real socket. The one about garden updates no longer checks that a dropped client misses its backlog: the connection is reset, so it can read nothing more.
- The usage test no longer checks the totals right after a restart. They lag by up to the 30 s save interval.

Checked: a sharded run of `internal/daemon` and `cmd/attnd` passed except for `TestAnOutpostSessionStaysOpenAndTakesMailWhenTheOutpostRestartsDuringItsCompact`, which also fails on main when its restart is slow. The converted tests passed 600 of 600 under `-race`. An independent reader found three tests that passed with the product broken; each now fails, and no P0 or P1 is open.
