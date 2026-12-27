# A worktree or machine setting can no longer change without attn hearing about it

attn announces every change as a *fact* in an event log, and the app, phones and automations act on those facts. The log is in `home.db`, but worktrees and settings that belong to one machine, such as the Quick Capture shortcut, are saved in `machine.db`. SQLite cannot commit to two files at once here, so attn saved the change first and logged the fact second.

If attn was killed between the two, the change stayed and nobody was ever told. If only the second step failed, attn answered that a setting could not be saved, although it had been.

Now the fact is saved in the same commit as the change, in a waiting table inside `machine.db`. The store then carries it to the log, and does so again each time it opens.

```mermaid
sequenceDiagram
    participant D as attn
    participant M as machine.db
    participant H as home.db (event log)
    D->>M: one commit: new worktree + waiting fact
    Note over D,M: killed here? the fact still waits
    D->>H: log the fact with its id
    Note over D,H: killed here? the next carry sees the id and skips it
    D->>M: remove the waiting fact
```

For example, you change the Quick Capture shortcut and attn is killed just after the save. On the next start the shortcut is the new one, and the log gains exactly one `setting.changed` for it.

If the log cannot be written, the setting still counts as saved, and its fact follows with the next write of this kind or the next start, in the order the changes were made.

Both databases get a small upgrade, so an older attn refuses to open them afterwards. Facts about sessions copied from another machine are not part of this change: their rows live in a third file and are announced by a different path.
