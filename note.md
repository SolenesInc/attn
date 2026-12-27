# Two tests follow the bot chat that shows only messages

Nothing changes for a person. Since d7c4517 a bot's chat leaves out the line that says Claude Code compacted the conversation by itself, and an agent's launch no longer carries the removed setting. One test still expected that line, and one recorded launch still held the field, so main's checks failed.
