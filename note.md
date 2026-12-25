A shell you reload just as it ends no longer comes back marked as exited.

Say a shell ends with `exit 42` and you reload it at once. attn notes an exit twice: first as *held*, while it cleans up after the ended program, then as *settled*, once that is done. When the reload finished between the two, it correctly forgot the held exit, and then the settled one brought it back. The new shell ran, but attn showed it as exited with code 42.

Now the settled exit counts only while the held one is still there. Once a new run has cleared it, the late report is dropped.

```mermaid
sequenceDiagram
    participant S as Ended shell
    participant D as Daemon
    participant A as App
    S->>D: exit 42
    D->>A: exit 42 (held)
    A->>D: reload
    D->>A: new shell runs, exit cleared
    Note over D: cleanup of the old run ends
    D--xA: exit 42 (settled), before: shown on the new shell, now: dropped
```

The Go daemon and the Rust daemon both had this, and both are fixed.

The failure on `main` that led here was a smaller thing: a test reloaded the shell before the app had received the last update about the ended one, and read that update as the new shell's. The test now waits for the daemon to settle first, and checks the same thing as before.
