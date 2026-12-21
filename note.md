Bots at the home, behind the experimental setting `bots_enabled` (needs `chat_agents_enabled` and `modules_enabled`). A bot is a permanent agent with one chat that can't be closed, instructions, and a folder in the Notebook; `attn bot new|set|remove|ls|show`, the `bot_*` tools and the app's `bot_new`/`bot_set`/`bot_remove` all go through one operation each, and `bot.changed`/`bots_updated` carry the change. The app does not show bots yet.

How a bot's instructions reach its agent:
- Claude: they are system text, and only a bot's chat turns Claude's system-prompt snapshot off. A change stops the idle agent, which resumes the same conversation with the new text, so a compaction can't drop them.
- ACP agents: they ride with the next message. One counter (`given`) replaces the `owesInstructions` flag: a finished compaction sets it to "none", so the next prompt carries attn's text again; agents that take the text in their session (Codex) are not re-sent.

A bot's reply marks its row and rings the phone only when the user is elsewhere; bots stay out of the queue and attention checks.
