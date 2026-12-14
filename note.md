A chat's agent now reaches attn the way a terminal's agent does (behind `chat_agents_enabled`). Its process gets attn's instance routing, `ATTN_INSIDE_APP`, attn on `PATH` and `ATTN_TERMINAL_ID=chat/<session>`, which the daemon resolves to the chat. So `attn presence` works in the agent's shell, and commits made there carry `Attn-Session`. One function, `launchenv.Agent`, builds this for terminals and chats.

Every chat agent now gets attn's launch instructions. An agent that takes no system prompt and no attn tools, as Pi, gets them in front of its first prompt, worded for the `attn` command.

Trade-off: a program attn downloaded keeps its own folder ahead of attn's on `PATH`, so codex-acp still finds its pinned codex.
