Agents now always call attn through its MCP tools. The Agent tools setting is gone, and a stored `agent_tools_enabled` row is deleted. Harnesses that don't get the tools (Sigma and plugin servers until they register, and plugins that don't ask for them) keep the CLI words.

A week of real agent calls (9,345, issue #966) drove fixes to where agents retried:

- `seed_show({section})` answers only that part. The daemon slices it, so the CLI and `--json` agree.
- Inbox reads no longer echo their items twice, and a short message is never marked read unseen.
- Durations take days (`7d`), and targets take `session:<id>`.
- Refusals for harvest and attach say what `pr` and the move or copy mode are for.
- Tool descriptions show return shapes and length limits.
- A crew member reads calls throughout: its launch, its garden block, the mail that starts it, `crew prime`, and its close, switch and away requests. Its priming follows its own launch.
