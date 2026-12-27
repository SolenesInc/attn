# Files go back in Codex, OpenCode and Pi chats too: now tested

Files that go back with a chat landed at 2516aaf1c4, just after Codex, OpenCode and Pi chats learned to go back. Its tests drove Claude Code alone. These two cover the other three. No product code changes.

- Going back with the files returns them, and the agent reads the summary of the turns that left, then which files went back.
- When the agent refuses to cut its session, the files return to what they were and your words come back.

A Codex chat has no Bring back, so there the files that left are not returned by attn.
