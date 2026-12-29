When attn is stopped or crashes while it is starting a delegated agent, the next start now picks up where it left off. Before, two moments went wrong.

**A delegation that had failed could start again.** attn wrote the failure on the seed first and marked the delegation as failed second. A stop between the two left a seed that said "failed" and, after the restart, an agent working on it. attn now marks the delegation as failed first, and saves the reporting as a job in the same database transaction. The job gives the seed back to whoever had it and writes the note, also when attn stops in between.

**A delegation could refuse its own worktree.** attn makes the worktree and then writes a small file in it that says which delegation it belongs to. A stop between the two left a folder without that file, so the restarted delegation took it for somebody else's and failed. git now locks the new worktree with the delegation's name as it makes it, and attn removes the lock once its own file is there.

What a restarted delegation does with the folder it finds:

```mermaid
flowchart TD
  A[Restarted delegation finds a folder at its path] --> B{attn's file names this delegation?}
  B -- yes --> G[Start the agent there]
  B -- no --> C{git lock names this delegation?}
  C -- yes --> D[Finish the checkout, write the file, unlock] --> G
  C -- no --> E[Fail and leave the folder untouched]
```

A few limits:

- If attn stops while it reports a failure, the note on the seed can appear twice.
- Starting a delegation in a new worktree now needs git 2.33 or newer, from 2021. The same holds for a session started in a new worktree on another machine.
- A worktree that a plugin makes gets no lock, so after such a stop it is still refused.
