**A new command family no longer has to fit the intent map under 4,096 characters.**

The intent map is the list of needs and tools that every agent reads. attn refused to build one over 4,096 characters, because Claude Code cuts MCP server instructions there. Every client that cut the map now gets it another way: Claude at launch and from its subagent hooks; Codex, agy and Pi at launch. So the total has no limit. With every setting on, the map is 4,107 characters, which main would have refused.

The limits on the texts that every request carries stay: the descriptions of `attn_do`, `attn_record` and the other tools, and each family's own text.

The session row grows to the wording approved on 2026-12-20, which had no room until now:

```diff
- Read past sessions; rename, snooze or unsnooze one
+ Read past sessions, and your own conversation from before a compaction; rename, snooze or unsnooze one
```

One boundary remains without a guard: a single row over 10,000 UTF-16 units would reach a Claude subagent as a preview. The longest row is 159 characters.
