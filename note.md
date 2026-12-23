Deletes the mode that ran the daemon inside the test process, with the hooks in the daemon that only it set. Production behaviour does not change.

Checks: ten shards of internal/daemon and cmd/attnd on 6551f16920. Two tests failed there and both fail on the parent too: TestAnAppBehindOnATerminalsOutput... (parent 2 of 120, here 2 of 120) and TestABackgroundParkedWorkingAgent... (parent 8 of 420, here 2 of 120). An independent read found no P0 or P1.
