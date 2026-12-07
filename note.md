Every Codex session now runs on its profile's shared app server. The plain Codex launch path is gone, and a session an older attn stored in a terminal of its own moves onto the app server at its next reload or launch, resuming its conversation (seed s-ejy4cp, plot s-292b5k).

- Proof: C4 wire tests (`codex_relaunch_wire_test.go`) fail before the change with `codex resume <id>` and no `--remote`, and pass after it, including a compacting close of the moved session and a stored row with no view record.
- Live: on a non-production instance with a copy of production data, a new Codex session, its reload, a daemon restart, and a ledger reopen of a copied Codex row stored as `terminal` all ran `codex resume <id> --remote unix://…`.
- Reviews: verify-harness, verify-docs, verify-tests and two adversarial readers (Sonnet). verify-tests found a moved session left with an unlinked monitor and a test that did not model a legacy row. Both are fixed here.
- Closes bugs 16d567a and 9a2ffc8: plugin MCP servers reach Codex only through the conversation config, never the TUI's argv or environment.
