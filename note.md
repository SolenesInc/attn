# Crew changes and failed automation runs finish after a stop

If attn's daemon stopped halfway through a change to your crew, the change stayed half done. Now the next start finishes it, or nothing of it is left.

| Stopped while | Before | Now |
|---|---|---|
| retiring a member | the member was retired, but its session stayed open and it still held its seeds | the next start releases the seeds, stops the watches and asks the session to close |
| creating a member | the name was taken by a member that did not exist | the name is free, or the member is there |
| moving or renaming a home | the files were in the new folder and the member still pointed to the old one | the files and the member are at one place |
| recording a failed or cancelled automation run | the run was delivered again | the run stays failed or cancelled |

Retiring, moving a home and ending a run now save their remaining work together with the change, as a job. The command waits for that job and answers as it did before. When the daemon stops first, the job runs at the next start.

```mermaid
sequenceDiagram
    participant You
    participant Daemon
    participant Disk as Saved state
    participant Job
    You->>Daemon: retire Keel
    Daemon->>Disk: Keel is retired, and the job that follows (one save)
    Note over Daemon: a stop can come here
    Daemon->>Job: run, now or at the next start
    Job->>Disk: stop watches, release seeds, ask the session to close
    Job-->>Daemon: what was released and closed
    Daemon-->>You: the answer, if you still wait
```

A job can run twice, so each one first looks at what is already done. A move, for example, looks where the files are: at the old place it moves them, at the new place it only saves the new path. When a move cannot be done, such as to another disk, files and member stay at the old place. A session is asked to close only once.

Creating a member needs no job, because its name and its record are now saved in one step.

Small leftovers are still possible. A stop at the wrong moment can leave the files of closed asks or an empty home folder on disk. A seed can get the note of its release twice, if somebody writes on it at that moment.
