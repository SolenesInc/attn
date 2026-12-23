Repairs `TestInForceScenariosReplayInProcess/lifecycle/scalar-line-open-call-and-ask`, red on main since dd0c3cfb4c.

The Go port was right: it rejects a waiting call before it fails the query, as the SDK does. The test driver wrote the two errors from separate goroutines, in either order. It now writes them in the order the port settles them, and the kernel replay checks that order in the port itself. 162 of 1000 contended runs failed before, 0 of 1000 after.
