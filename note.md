Two test fixes. The parked-agent test now waits until the daemon has applied the terminal's sign of work before it sends the prompt hook, the order real Claude Code has. The macOS watch test counts the daemon's open files; run on a Mac, it passes and the count sees the watcher (37 before, 50 after).

Paired runs of the parked-agent test, 3 rounds of 140 each:
base 1 exit 1 parked=4 load=34.20 51.98 52.00 02:36:07
fix 1 exit 0 parked=0 load=42.21 46.10 49.52 02:39:10
base 2 exit 1 parked=7 load=31.19 40.73 46.97 02:42:11
fix 2 exit 0 parked=0 load=41.31 45.53 47.91 02:45:38
base 3 exit 1 parked=5 load=33.52 40.57 45.67 02:48:26
fix 3 exit 0 parked=0 load=51.82 48.85 47.87 02:52:30

An independent read found no P0 or P1.
