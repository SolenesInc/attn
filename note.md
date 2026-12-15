OpenCode terminals (behind `opencode_terminal_enabled`): three fixes to what attn reads from a profile's OpenCode server.

- A read of a conversation's history, last reply or message window that starts the server now lets the server stop once no session uses it, as listing models already did. In practice a read starts a server only when it races the close of the profile's last session, because a closed session's reads are refused before they reach the server.
- The last reply skips an assistant message the model is still writing. Every read leaves out attn's launch instructions by the same rule.
- A new test checks that a terminal whose TUI switches to another session's conversation credits its tool calls, approvals and turn states to the one session that holds that conversation.
