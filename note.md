When a program ends normally, attn closes its session. On a machine that joined a home while it still had sessions of its own, that had stopped working: such a session stayed open for good. It closes again.

**Why it broke.** Since earlier today a session is closed by a saved job, so that stopping the daemon at the wrong moment cannot lose the close. Each kind of job says where it may run, and this one said "only at the home". But a machine keeps the sessions it had before it joined, and only that machine can close them.

```mermaid
flowchart LR
  A[Program ends on a joined machine] --> B[Exit and close job saved there]
  B -->|before: runs only at the home| C[Job never runs, session stays open]
  B -->|now: runs on every machine| D[Session closes]
```

The job leaves copies of the home's sessions alone, because the home closes those. The job that removes the worktree of a launch that was dropped had the same limit, and it now runs on every machine too.

**Failed automation runs.** A run now shows as failed a moment before its seed gets the note about it. That order is deliberate: it keeps a stop between the two from starting the run again. Whoever asked for the run still gets the answer only after the note. Four tests read the seed too early, and they now wait for the note.
