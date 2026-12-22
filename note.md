20 more tests that use a fake terminal now run against the daemon program instead of inside the test process. The tests changed only where they read the wrong clock or jumped over a check the daemon makes on the way.

One daemon change: the timer that rechecks an agent's state (working, stuck, waiting) now wakes the recheck the same way new evidence does. In tests this holds the step clock until the recheck is over. Before, a step could return first, and a test could read the state from before it. In production the recheck runs at the same times as before.
