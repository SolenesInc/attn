# OpenCode in terminal sessions, behind `opencode_terminal_enabled`

attn can now run OpenCode 2.5.1 in a terminal session. The feature is off by default; with it off, the OpenCode terminal adapter reports itself not offered and spawns are refused.

```mermaid
flowchart LR
  subgraph profile A
    S[OpenCode server PTY<br/>own OPENCODE_DB, password file] 
    T1[terminal: opencode --server] --> S
    T2[terminal: opencode --server] --> S
  end
  T1 -- observer plugin: route --> V1[per-terminal socket] --> D[daemon: Moved]
```

- One private OpenCode server per profile, in a PTY that outlives a daemon restart; the next daemon adopts it. It stops once no open session of the profile needs it, and a lost server relaunches its terminals on a new one.
- A launch creates its conversation once, with folder, model (`provider/model`), effort (variant), launch instructions and the initial prompt.
- A bundled TUI plugin reports which conversation each terminal shows: a fork moves the terminal to a new session, a child stays with its root's session, and opening an earlier conversation shows its session again.
- Resume checks for a closed session now carry the session, so an adapter can find the profile that holds the conversation.
- Not yet: turn delivery, transcripts and agent tools for OpenCode terminals.
