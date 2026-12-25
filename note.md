# The Rust daemon now serves the commands of attn to agents as tools and scripts

An agent can use attn in three ways: it types a command, it calls a tool, or it sends a small script that calls many commands. The Go daemon answers all three. The Rust daemon, which is being built next to it and is in no release, only knew typed commands. Now it answers tools and scripts too, for each command that it already has. Users see no change yet.

All three ways end in one place, so a command behaves the same however it is called:

```mermaid
flowchart LR
    typed[Typed command] --> layer
    tool[Tool call] --> who
    who[Who is calling?] --> layer
    layer[Checks the rights of the caller's session,<br/>then runs the command]
    script[Script in its own process] -- each call --> layer
    who --> script
```

- **Who is calling.** attn gives each agent a signed token when it starts it. The daemon checks the token on every call and works out the session from it. A call can then do what that session may do, and nothing more.
- **Scripts.** A script runs in a separate process and gets no functions for the network or files. It can only ask the daemon to run commands. When the agent gives up or the script runs too long, the process is stopped.
- **After the answer.** Some calls must finish a step once the agent has its answer. Closing the session that asked is the clearest case: if attn closed it first, the agent would never see that the call worked. That step now starts when the last byte of the answer is written, or when the agent has hung up. The agent's next call on the same connection waits for it.

Commands that the Rust daemon does not have yet answer that they are missing. Agents themselves cannot start on it yet either, so most tests of these tools wait for that.
