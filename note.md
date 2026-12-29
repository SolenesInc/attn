# Four cleanup tests wait for attn's jobs before they read or act

These tests could fail by timing. attn itself was right in all of them.

| Test | What it did too early |
|---|---|
| The note on a removed worktree's seed | Read the note before the job that writes it had run |
| The note after a cleanup that a crash cut off | The same |
| Two tests of the removal preview | Made worktrees look old while a cleanup could still run and remove them |

The first one failed once in CI. The preview tests became open to it when cleanup moved to one rule (f562e10a29), which also removes idle work that is not merged.

Each test now waits until the jobs are done. No assertion changes, and only tests change.
