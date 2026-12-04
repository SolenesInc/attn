The weekly Rune sync can now measure attn's app gates on the MacBook from oma, and `docs/internal/perf-testing.md` says how. A run at main f3e6f5f06 took 141 s to build and 976 s for idle1, quiet4, rest, stream and launch. The window stayed parked and never took focus.

The rest workload now counts Apple's Metal driver releasing its heap after launch as `metalHeapPurge` instead of `timer` (the user's choice, ask a-rp6902). Before, that driver work would have blocked a pin about one week in five under D6. Every other timer still counts.
