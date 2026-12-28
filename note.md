# Outposts clean up idle worktrees by the home's rule

With idle cleanup on, an outpost now removes a worktree that nobody has used for the idle window, whether or not its branch is merged. Until now only the home did that, and outposts kept unmerged worktrees for ever.

Nothing is lost. attn first saves the worktree in the repository's own Git and keeps the branch. Reopening the session or the seed from the home puts the worktree back at the same path.

Before a machine removes an unmerged worktree for the first time, the home raises one notification and that machine waits 3 days. Merged worktrees go in the meantime, as before.

```mermaid
sequenceDiagram
  participant O as Outpost, hourly pass
  participant H as Home
  participant P as Person
  O->>H: Which worktrees are in use?
  H-->>O: Sessions and seeds that hold them
  O->>H: I am about to start removing idle, unmerged worktrees
  H->>P: One notification for this machine
  Note over O: waits 3 days
  O->>O: Save the worktree, then remove its folder
  P->>H: Reopen the session
  H->>O: Put the worktree back
```

An outpost that cannot reach its home removes nothing, because only the home knows which sessions and seeds use a worktree. A machine that already removed worktrees by this rule does not warn again.

The preview now also names the worktrees that the save would refuse, so its count matches what goes. And looking at a worktree no longer makes it look used: the check used to rewrite Git's index file, which counted as activity.

The cleanup could also stay busy for more than a minute (s-y7v0d2). Before it decides, it reads which files and folders every program has open, and it looked up every folder on each of those paths. A program that held 2,000 folders open, each inside the last, was enough. attn now compares the paths as the system gives them. The same test took more than 60 s before and 3.4 s after. When a test waits in vain for a daemon's work, its failure now names the job, bus consumer or caller that is still busy.
