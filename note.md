`attnd _bridge` now exits cleanly when the daemon closes first. On Linux, a daemon that closed with input unread made it exit 1 with "splice: connection reset by peer", so the other machine showed that text as an outpost's last error, and `TestBridgeExitsWhenDaemonClosesWhileStdinStaysOpen` failed on main now and then. The test now reproduces the fault on every run.

A second commit keeps `TestAGitHubWorktreeWaitsForASignedInClientToLearnWhereItsPullRequestsMerge` off the machine's real `gh` sign-in. It stopped this landing's first gate.
