# A check refuses agent names in the daemon's shared code again

attn runs many agents, so shared code must not know one of them by name. A check
refuses names such as `"claude"` there. It read the daemon while that was written in
Go, and nothing of the Rust daemon. It reads both the daemon and the clients now, in
the landing gate and in CI.

```text
harnesslint: generic code names a built-in harness:
  rust/attnd/src/monitor.rs: names "claude"
Ask the harness instead: its facts are in the harness catalog that the daemon pushes.
```

It found one real case. attn asks a small model for a session's title, for its state,
and whether it needs you. When the session's own agent takes no such questions, as with
an agent from a plugin, the daemon had Claude written in as the stand-in.

```mermaid
flowchart LR
  Q[attn has a question about a session] --> O{Does the session's own agent take questions?}
  O -- yes --> A[Ask it]
  O -- no --> F[Ask the first agent that does]
```

The first agent that does is still Claude, so nothing changes for you today.

The check skips eight places where the name is right, such as each agent's own code and
the database updates that hold what older versions stored. It also used to stop reading
a Rust file at the first mention of its tests. 31 files mention them near the top, so
most of their code went unread. It now stops only where the tests begin.
