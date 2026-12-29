# Ended sessions and dropped launches are cleaned up after a stop

When a program such as an agent or a shell ends normally, attn closes its session. When you close a session that never got as far as starting, attn removes the worktree and branch it had made for it. Both now also happen when attn stops in the middle.

Before, attn did each of these in two steps and remembered the second one only in memory:

- It saved that the program had ended, and then closed the session. If attn stopped in between, the session stayed open for good, because the next start leaves a session with a saved exit as it is.
- It removed the session, and then its worktree. If attn stopped in between, the folder stayed on disk and nothing knew of it any more. If it stopped after the folder was gone, the branch stayed.

Now the second step is written down as a job in the same database transaction as the first. Either both are saved or neither is, and the next start runs the jobs that are left.

```mermaid
sequenceDiagram
    participant P as Program
    participant D as attn
    participant DB as Database
    P->>D: exits normally
    D->>DB: save the exit and the job "close this session"
    Note over D: attn stops here
    D->>DB: next start: which jobs are left?
    DB-->>D: close this session
    D->>DB: close it
```

A job can run twice, so each one looks at what is there first. The closing job leaves a session alone when it runs again, when you stopped it yourself, or when its launch still has to be retried. The cleanup job goes on where the first run was cut. It deletes the branch only when the launch made that branch and nothing has been committed to it since, and it keeps a worktree in which another session runs.

A worktree that could not be removed is now tried again a few times, where attn only wrote a line in its log before. One limit: if attn's home moves to another machine before the cleanup has run, the worktree stays on the old machine, and the log says so.
