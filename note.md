Tests that step the daemon's clock can now step past everything the daemon measures from a stamp: how long a session has been silent, how long a phone push is held, when an ask's default falls due, and what a restart counts as old. Before, those stamps stayed on real time, so such tests sat the wait out or reached inside the daemon. Resends, retries and view refreshes wait on the same clock, and a lint rule refuses new real-time waits in daemon code.

Nothing changes for users: the daemon people run has no step clock.

This also fixes TestAPhoneReadsAndDrivesAChatOnAnOutpostAndALateStopSparesTheNextRun, which failed every run on main since 37e2447e27.
