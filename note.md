**ACP chats stop their agent after 15 idle minutes and resume on the next input** (behind `chat_agents_enabled`).

A waiting claude-agent-acp costs about 306 MB. After 15 minutes with no turn, no work the agent started by itself, no stored input and no background command left running, attn stops the agent. The next input starts a new one that sends `session/resume`, else `session/load`, else starts a new session and shows a `reset` notice. 77% of 4,915 next prompts in 627 Claude Code sessions came within 15 minutes, and a resume takes about 1.05 s.

Also: a stop now ends work the agent started by itself, as interrupted. An agent that cannot start now ends the waiting inputs' runs as failed with the reason, and continue sends them again.
