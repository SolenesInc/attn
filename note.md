# Twelve more of attnd's unit tests live in the crates below it

The fourth of the landings that take the unit tests out of the daemon's crate, so that a landing compiles the daemon once instead of twice. 35 of the 53 are out now.

- `attn-store`: the packed copy of a kept conversation.
- `attn-session-monitor`: which phase a session is in and who starts or ends it, and what an agent's machine needs of its home to start the agent.
- `attn-asks`: the window of time of `session list`, next to the time zones it is counted in.
- `attn-machine`: the starts that were given to a machine and that nothing stored shows yet.

Nothing behaves differently, and every moved test has the same name and body as before.
