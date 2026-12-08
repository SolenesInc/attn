Mac stack tests no longer die at their first daemon start with 'signalled "" instead of ready'.

Since 0de21bdd92, testworld hard-linked the shared `attn` and `attnd` into every world. On macOS, a new hard link voids an executable's first-run scan, and macOS SIGKILLs any exec waiting in that scan when another link lands.

Each world now gets its own copy, and each install runs `attn --version` once so the scan happens during setup and not inside a test's deadline. The trade-off is that outpost tests are slower on the Mac (about 1.7× in a replay of the landing gate), as they were before 0de21bdd92. Follow-up `s-ws585h` looks into skipping the scan for attn's agents.
