The Go port of the Claude Agent SDK is level with SDK 0.3.356 again, apart from three new alpha APIs that wait for a decision.

- **Sandbox rules merge as the SDK merges them.** With the `sandbox` option beside settings that hold their own, both `filesystem.ask` lists apply, and a settings `allowRead` entry inside a path the option asks about or denies is dropped. No code in attn sets the option today.
- **A stdout line that is no frame ends the query and stops the CLI.** Before, a chat's turn stayed open for good, and so did a query whose CLI ignored the end of stdin. No real Claude Code is known to write such a line.
- **Two CLI fixes need no change here.** New scenarios show that the answer of a woken background subagent arrives, and that a pending wakeup keeps background work running past the 10-minute ceiling.
