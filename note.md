In a chat on Claude Code, Codex, agy or OpenCode, the agent now runs attn's safe tools (`attn_record`, `skill`, `ask`) with no card and no reviewer, in Accept edits and in Auto. Terminals already did this, and both now read one list, `harness.ApprovedAgentTools`.

`attn_do` and every other MCP server's tools are still checked as before.

Codex now gets attn's MCP server through `CODEX_CONFIG` instead of `session/new`, because codex-acp drops tool approvals from servers named there. The config names the credential's variable, not its value.
