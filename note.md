Chats now show their agent's compactions. Each compaction is one line in the chat ("Compacting when full…", then "Compacted when full · 980k → 2.9k tokens" or "Compaction failed: …"). While it runs, the chat reports status compacting since its start and the session shows working (compacting). A compaction while idle opens no turn and rings nothing. ChatState also carries the context window and the point where the agent compacts by itself, for the meter U1b drew.

- Claude: reads Claude Code's status and compact_boundary frames.
- Codex and OpenCode: attn now declares ACP's session.compaction and reads compaction_update.
- OpenCode: gets attn's instructions again in the next prompt after a compaction.
- Pi: its own compactions stay invisible, since pi-acp sends them only as text.

The session monitor gains a path for sessions whose harness owns their state, so a chat can show working while it compacts. Before this, the resolver's compacting state was vetoed there.