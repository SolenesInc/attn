attn's command directory can now travel in an agent's launch text. A harness that carries it there connects to `/mcp?map=launch`, where the server leaves out its own copy. Claude Code cuts the server's copy at 4,096 characters, and the directory is at 4,086. No client uses the new route yet, so what agents read today is unchanged. The next landings move Claude, Codex, agy and Pi one at a time.

**What you may notice**

- Each open chat with attn's tools restarts its agent once after this version starts, and resumes the same conversation. After that, a change to the directory, such as turning on bots, reaches open chats too.
- A chat no longer restarts its agent while background work is running. Before, a changed setting could end a subagent or command that was still going. The chat now gets the new instructions once that work ends. A command that never ends, such as a dev server, holds them back until it stops.
