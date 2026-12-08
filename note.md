ACP chats (behind `chat_agents_enabled`) no longer stop taking input after updates that arrive with no prompt open:

- A late `tool_call_update` after a stop, as claude-agent-acp sends when it closes a stopped subagent's calls, now sets the call the chat already has instead of adding it again. The add used to make the chat log refuse the batch forever.
- Work Claude starts by itself now ends at the `usage_update` that carries a cost, whatever its `_meta`. Scheduler-fired turns have no origin, so their run never ended.
- Only Claude opens runs of its own, and not between a stop and the next prompt. Codex's model warning after `session/load` no longer holds the chat.

The chat-screen test helper now applies every courier op (`internal/timeline/timelinetest`), not only splices.
