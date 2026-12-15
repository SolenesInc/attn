OpenCode terminals (still behind `opencode_terminal_enabled`) now run their turns through the profile's OpenCode server, the way attn's built-in harnesses do:

- attn follows each conversation's turns over the server's event stream for state, approvals, asks, title, usage, transcript and last reply. Peer messages and compaction go in as queue, steer or interrupt.
- Tool calls and `attn` in OpenCode's shell count as the session that shows the calling conversation. A subagent's calls count as its root's session.
- A failed turn (for example a 401 from the provider) stays `stop_failed` until the next turn. The TUI's own `idle` report no longer hides it.
- Compaction runs only between turns: OpenCode would queue a mid-turn compact as a steer, so attn re-places it at the turn's end.
- A server that started before attn's tools or a plugin's MCP servers changed is replaced once no session uses it. Conversations get the tools form of the launch instructions only when their server carries the current tools.

Trade-off: a server shared by live sessions keeps its old configuration until they close, so attn never kills a running conversation's server to pick up a new plugin.
