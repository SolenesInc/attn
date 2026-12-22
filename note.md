# Claude Code subagents now know what attn can do

Every subagent a Claude Code session starts now begins with attn's intent map, the list that says which attn command fits which need. Before, no subagent got it, even with all of attn's tools. The session itself now reads the map in its launch instructions instead of from attn's tool server, where Claude Code cuts it at 4,096 characters.

```text
            launch instructions ──▶ lead ──▶ /fork (same prompt)
intent map ─┤
            SubagentStart hooks ──▶ every other subagent
```

- Claude Code passes on 10,000 UTF-16 units per hook, so a longer map goes out as several hooks split between rows. They can arrive in any order.
- Terminals now start Claude Code with `--system-prompt-snapshot off`, as chats do. Without it, a resumed conversation keeps its old instructions, and one begun outside attn had no map.
- With `disableAllHooks` in your Claude settings, subagents still get no map.
