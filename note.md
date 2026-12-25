# The Rust daemon runs chats, shared Codex and terminals of agents

The Rust daemon is being built next to attn's Go daemon, feature by feature. It is in no app, package or release, and the
Go daemon calls none of this code, so nobody's attn changes with this landing.

```mermaid
flowchart LR
  app[App or phone] -->|says, watches| chats
  agent[Agent] -->|opens, reads, types| terminals
  subgraph daemon[Rust daemon]
    chats[Chats] --> harness[Harness: Claude, Codex, Pi and others]
    codex[Shared Codex] --> harness
    terminals[Terminals of agents]
    move[Move to a newer host]
  end
  move -->|keeps programs running| terminals
```

**Chats run** on every harness: start, watch, talk, switch, resume, cards, approval rules and accounts. Routines and bots use
them now, so a routine's run no longer waits.

**Shared Codex** restarts, updates itself and lists its machines. A side conversation shows as a session.

**Agents use terminals**: they open, run in, read, wait for, move and close them. An ask runs its command block in a shell.

**Terminals survive a new build.** At its start the daemon moves running terminals to a host of its own build, and the
programs in them run on.

**The app shows the harnesses that are really there**, those of plugins too, with their models.

**Fixes from reviews** of sessions, plugins, crew and delegations. Mail that waits for a seed's next tender rings that
tender now, and a full disk fails one write instead of ending the daemon.

**About 680 more tests of the Go daemon now judge the Rust one too.** One test of phones no longer waits for a notice that a
fast reconnect never sends.
