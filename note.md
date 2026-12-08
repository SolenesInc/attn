# Codex as a chat over ACP (behind `chat_agents_enabled`)

With `chat_agents_enabled` on, the launcher offers **Codex chat**: Codex through
`codex-acp`, on the same ACP adapter as Claude chat. It is a harness definition
only (executable `codex-acp`, `ATTN_CODEX_CHAT_EXECUTABLE`, the Codex mark, the
ChatGPT provider). Off by default, nothing changes.

**One Codex thread, one app server.** `codex-acp` runs its own Codex app server
over the same `CODEX_HOME` as terminal Codex, and a thread loaded by two app
servers is written by both. So a conversation is now refused to a harness
other than the one whose open session holds it:

```mermaid
flowchart LR
  T[terminal Codex: resume X] -->|Prepare| H{harness.HeldElsewhere X}
  C[chat spawn naming X] -->|Admit| H
  H -->|Holding X| S[(attn.db sessions)]
  H -->|Holding X| L[(chatlog.db agent_session)]
  H -->|held by another harness| R[refused, naming X and the holder]
```

A chat's agent keeps running after `chat_agents_enabled` is turned off, so the
chat log is read whenever it exists; a home that never ran a chat never opens
it. A `/resume` typed inside a running Codex loads the thread before attn
hears of it, which attn cannot stop.

**Not measured live:** no Codex sign-in exists in test-accounts, so no live
Codex turn has run. The fake replays what the ACP spike recorded from
codex-acp 2.13.0 (initialize, session/new, and a signed-out turn that fails
with `Authentication required`). See `docs/internal/harnesses/codex-chat.md`.
