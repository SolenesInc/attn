Fixes a flaky test: it asserted on a prompt before the daemon had read it from the raw WebSocket. Failed 4 of 240 runs before, 0 of 120 with the fix.
