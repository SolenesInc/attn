attn's port of the Claude Agent SDK now ends a call that is still waiting as the SDK does. When Claude Code exits, the call gets the query's own error, and `close()` rejects it at once instead of up to 7 seconds later. What a chat shows when Claude Code crashes is unchanged, with a test for it.

A parity replay test that sometimes lost a callback's answer under load is fixed too.
