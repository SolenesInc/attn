# Catch fast runs (experimental, off by default)

A run that started and ended between two of the session resolver's passes went unseen. The pass found the same settled state it already showed, so nothing happened. A Sigma Continue that the provider refused at once left the mail it held unread. In queue mode, a quick Claude run opened no turn. Production's resolver lag reaches 601 ms.

With **Catch fast runs** (`state_replay_enabled`) on, each evidence write on a session that is not working remembers a working resolution. If the next pass finds the session settled again, it applies the working state it missed and then its own resolution, under one lock with a single publish. The run is recorded, the turn opens, and the mail is delivered. The app sees only the end state, so the tile never flips through the run.

```mermaid
sequenceDiagram
  participant E as evidence writes
  participant R as resolver pass
  E->>E: working (remembered)
  E->>E: idle
  R->>R: apply working, then idle
  R-->>App: one publish: idle, turn open
```

Trade-off: only the missed run is replayed, not every write. Replaying each write also applied states that a timely pass never shows: the idle a server-backed failed run passes through before its failure lands, and the busy heartbeat of a shell's instant command. A busy heartbeat is never replayed. Hidden Codex still drops fast settled reports itself (`internal/harness/codex/hidden.go:308`), so it stays outside this fix.
