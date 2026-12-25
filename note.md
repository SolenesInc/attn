The Rust daemon can now do most of what attn does with your repositories: find and clone them, make, sweep, delete and restore worktrees, and follow pull requests. Nothing calls this yet. attn still runs the Go daemon, and no release contains the Rust one. The Rust daemon's commands use it next.

A worktree can hold your only copy of some work, so this is what stands between it and a removal:

```mermaid
flowchart TD
  ask["You or an agent delete a worktree"] --> gate
  sweep["Hourly sweep picks an idle one"] --> second["Decides a second time,<br/>now that nobody else can touch it"] --> gate
  gate["Lease on its folder and branch"] --> safe{"Can everything in it<br/>come back from Git<br/>or be rebuilt?"}
  safe -->|"no, or attn cannot tell"| kept["It stays, and attn says why"]
  safe -->|yes| save["Save its commits and approved<br/>changes to a local Git ref"]
  save --> same{"Did it change<br/>while attn was saving?"}
  same -->|yes| kept
  same -->|no| remove["Remove the folder"]
  remove -.->|"restore, or reopen its session"| ask
```

- **A failure to look counts as a reason to stay.** For example, when attn cannot read which seeds were worked on in a worktree, it keeps the worktree. It never takes "I could not check" for "nobody needs it".
- **A session that starts in a worktree attn is putting back waits for it.** One that starts in a worktree attn is removing is refused, with the reason.
- **Your work goes first.** As soon as you do something with any worktree, a running sweep ends and tries again an hour later. Git commands you wait for go ahead of background ones.

What the sweep decides is compared with the Go daemon's own answers. For example, with 10 GB free, a worktree idle for 9 days goes and one idle for 2 days stays, because one used in the last 3 days is never removed to make space.

Some things stay as they are in Go for now: asking other machines, plugins that make worktrees, and everything that needs your seeds. Until those are converted, the Rust daemon treats seeds as unreadable and so removes nothing.

The Rust git code also changed where it looks at your folders. A folder on a disk that stopped answering, such as a network share, now blocks only the calls that name it, and not the daemon's own files.
