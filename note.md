Two fixes from the review of 81f3259bc (plugin discovery).

**Shared Codex no longer hands a user's MCP token to a plugin.** A plugin MCP server named like one in the user's own Codex config (`config.toml`, or a trusted project's `.codex/config.toml`) was merged by Codex into the user's entry: the plugin's URL then received the user's `bearer_token_env_var` token. Measured on codex 0.167.0 with a header-recording listener, then re-run on a live instance after the fix. Shared Codex now asks the app-server's `config/read` for the conversation's folder and leaves out each plugin server whose name it lists (the user's server wins), and logs `left out`. The plugin guide's MCP bullet says so. Plain Codex and Claude Code are unchanged.

```mermaid
flowchart LR
  A[thread/start, resume, fork] --> B[config/read for the folder]
  B --> C{plugin server name listed?}
  C -- yes --> D[left out, logged]
  C -- no --> E[sent as per-conversation config]
```

Known gap: on a resume or /side fork with no cwd, Codex loads config from the thread's recorded folder, while attn asks about the terminal session's folder. A trusted project-level server of the clashing name can be missed when a conversation from another folder is resumed. The user-level case is not affected.

**A plugin skill's scripts stay executable.** The sync wrote every skill file 0644, so `scripts/*.sh` could not run. It now mirrors the execute bit, which also repairs files an earlier sync installed (at daemon start).

Reviewed by Sonnet 5.5 readers (same model as the author): verify-harness, verify-tests, verify-docs and an adversarial pass, with no P0/P1 left open.