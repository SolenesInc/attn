# Harness behavior

External behavior of each harness where attn meets it. Every claim must be
checked in the harness's source or with a binary probe and tagged with its
version; never add or rely on a claim from memory. Group facts by topic and
replace superseded findings rather than appending probe logs.

## Per-harness references

One file per harness, with a part per session kind it runs in.

- [Claude Code](harnesses/claude.md): in a terminal, hooks, idle compaction,
  trust, skills, OSC 7501, MCP, mods, agent view, model call spare; in a
  chat, `claude-agent-acp` over ACP, restarts, attn's tools and instructions,
  work it starts by itself, usage, titles, calls, permissions, model and
  sign-in.
- [Codex](harnesses/codex.md): in a terminal, hooks, skills, `/side`,
  rollouts, local memories, updates, `codex exec`, and the shared app-server
  under the `--remote` TUI; in a chat, `codex-acp` over ACP and how it
  differs from Claude Code's chat.
- [OpenCode](harnesses/opencode.md): in a terminal, the private server per
  profile, its API and the view observer plugin; in a chat, where it differs
  from Claude Code's chat.
- [agy](harnesses/agy.md) and [Pi](harnesses/pi.md): chats only; where each
  differs from Claude Code's chat: tools, instructions, own turns, sign-in.

## Cross-harness invariants

- **Caller identity at the boundary:**
  - Terminal-bound harnesses: `ATTN_TERMINAL_ID` (legacy `ATTN_SESSION_ID`);
    CLI commands resolve to the terminal's current conversation when the
    command starts, hooks when the report arrives.
  - Codex (server-bound): hooks carry `session_id` on stdin, shell tools
    get `CODEX_THREAD_ID`, MCP `tools/call` gets `_meta.threadId`. Ephemeral
    `/side` shell tools get the terminal's `ATTN_TERMINAL_ID` and credential;
    its hooks resolve to no session.
  - Chats: the agent's process gets `ATTN_TERMINAL_ID=chat/<session>`, which
    the daemon resolves to the chat; its MCP calls carry the chat's credential.
  - Plugin drivers retain `session_id` as the wire spelling for the terminal.
- **Agent credential never appears in argv:** any local user can read `ps`.
  Pass the credential only via env (`ATTN_AGENT_CREDENTIAL` expanded by Claude
  `${ATTN_AGENT_CREDENTIAL}`) or over the server channel (Codex
  per-conversation `config`). Guarded by
  `TestNoProcessALaunchStartsHoldsTheAgentCredentialInItsArguments` (`cmd/attnd`).
- **Running version in transcripts** (stays accurate after on-disk updates):
  - Claude Code `[2.1.302–310]`: top-level `version` on every JSONL line
    (newest `version` within 38.8 KB of EOF across 300 transcripts).
  - Codex `[0.162.1]`: first line is `session_meta` with `payload.cli_version`
    (~23 KB).
- **One conversation in one session kind at a time:** a conversation that an
  open session of one kind holds, including a chat's harness session read
  from the chat log, is refused to a launch of the other kind and to a
  running session of the other kind that reports it (`heldInOtherKind` in
  `internal/daemon/session_lifetime.go`). Two terminals of one harness may
  share a conversation. Guarded by `internal/daemon/codex_chat_wire_test.go`
  and `internal/daemon/session_kind_launch_wire_test.go`.
- **No MCP push starts a turn for an idle Claude Code or Codex agent:** see
  their files. Tell an agent something through its inbox.
