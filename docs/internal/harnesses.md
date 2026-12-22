# Harness behavior

External behavior of each harness where attn meets it. Verify every claim in the
harness's source or with a binary probe and tag it with its version; never add
or rely on a claim from memory. Group facts by topic and replace superseded
findings rather than appending probe logs.

## Per-harness references

One file per harness, with a part per session kind it runs in, and one for
what it runs with no session:

- [Claude Code](harnesses/claude.md): terminal (hooks, idle compaction, trust,
  skills, OSC 7501, MCP, mods, agent view), chat (the user's `claude` over
  stream-json, through attn's SDK port), and headless (model discovery,
  one-shots, the vision check, the spare).
- [Codex](harnesses/codex.md): terminal (hooks, skills, `/side`, rollouts, local
  memories, updates, `codex exec`, shared app-server) and chat (`codex-acp` over
  ACP).
- [OpenCode](harnesses/opencode.md): terminal (private per-profile server, API,
  view observer plugin) and chat (`opencode acp`).
- [agy](harnesses/agy.md) and [Pi](harnesses/pi.md): chat only over ACP.
- [attnx](harnesses/attnx.md): chat only over `attnx serve`.

## Cross-harness external constraints

- **Agent credentials never appear in argv:** any local user can read `ps`. Pass
  credentials only via environment variables (`ATTN_AGENT_CREDENTIAL`) or over a
  private server channel.
- **Running version in transcripts** (stays accurate after on-disk updates):
  - Claude Code `[2.1.302–310]`: top-level `version` on every JSONL line
    (newest `version` within 38.8 KB of EOF across 300 transcripts).
  - Codex `[0.162.1]`: first line is `session_meta` with `payload.cli_version`
    (~23 KB).
- **No MCP push starts a turn for an idle Claude Code or Codex agent:** tell an
  agent something through its inbox.
