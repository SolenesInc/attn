Deleting a worktree while a session runs in it is now safe against a daemon that stops at the wrong moment. After the next start the session is closed and the seed that was worked on there has its note.

Deleting a worktree takes several steps: its files are saved, attn forgets the worktree, its sessions close, and its seeds get a note. A stop between two steps used to leave the rest undone for good. The worktree was gone, but its session stayed in the list.

Now attn forgets the worktree and writes down what is left to do in one step, so there is never one without the other. What is left to do is a background job, and the daemon picks it up again when it starts.

```mermaid
sequenceDiagram
    participant U as You
    participant D as Daemon
    participant M as machine.db
    participant H as home.db
    U->>D: delete the worktree
    D->>M: forget the worktree and save the job, together
    Note over D,M: a stop from here on loses nothing
    D->>H: move the job to the queue
    D->>D: close the sessions, note the seeds
    D->>U: deleted
```

The delete still answers only once the sessions are closed.

On another machine of yours, the sessions and seeds are kept at the home machine. When the home can't be reached, the job waits and tries again every minute, without counting that as a failure. If the worktree was made again at the same path meanwhile, its sessions stay open. In that case the seeds get no note about the old one.

The queue of background jobs changed too. A request that arrives while the same job starts or ends is no longer lost. Restarting the daemon no longer uses up the attempts of a healthy job. When a job crashed the daemon on its last attempt, attn tells you that it failed.

One small oddity remains: a stop just after the seeds got their note can give them the same note twice.
