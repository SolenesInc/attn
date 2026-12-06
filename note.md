Corrects the codex-app-server doc: the "known gap" for a cross-folder resume does not exist on the path attn launches.

A real Codex 0.167.0 TUI started as `codex resume <id> --remote … -C B` sends `thread/resume` with `cwd: B` for a conversation recorded in folder A, so the folder attn checks for a plugin MCP name clash is the folder Codex loads. Measured through a logging proxy between the TUI and a real app-server. The `/resume` picker and `/side` forks were not measured; the doc says so.

Docs only. Retracts the sentence landed in b7a7b6097.
