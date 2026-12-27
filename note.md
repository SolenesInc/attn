A new worktree of attn now gets the debug daemon in about 8 seconds, where it used to compile it again for about four minutes. The machine already had every compiled part. The parts were stored under names that contained the worktree's own path, so no other worktree could use them.

This works for plain `cargo` on a machine with mbx, the build cache behind `cargo` on our Mac and Linux machines. Without mbx, nothing changes.

```mermaid
flowchart LR
  L[a landing on main] --> B[scripts/build-main-attnd]
  W[a new worktree, if main moved] --> B
  B --> S[(mbx's store on this machine)]
  S -->|about 8 s| N[cargo build in a new worktree]
  S -->|about 34 s| E[first edit there]
```

Three things held the path of a worktree:

- **Files that a crate embeds**, such as prompts and database migrations. The build now copies them into its own folder first.
- **The crates in `cli/`**, which lie outside the Rust workspace. Cargo puts the full path of such a crate into the id of everything that uses it. The workspace now reaches them through the link `rust/cli`.
- **mbx itself**, which shares such parts only when it is told to. `rust/.mbx.toml` tells it.

The parts must be in the store before a new worktree can use them. On Linux, the script that already builds the newest main after each landing now fills the store too. Creating a worktree starts the same script in the background if main has moved since its last build.

Two cases still compile everything once: a worktree created right after main moved on another machine, and the first worktree on each new main on a Mac, where that script does not run.

This needs our mbx 2.6.0-fork.4, which our Mac, ai-sandbox and oma already run. Older versions could give a worktree the text of another worktree's migration, because attn's Rust code reads files outside its workspace.

The landing gate and the store of finished daemons build as before. They turn the sharing off, because they check that every generated file lies in their own folder.

| Debug daemon, Mac, 4 jobs | Time |
| --- | --- |
| From nothing | 248 s |
| New worktree | 8 s |
| First small edit there | 34 s |

The last commit is a small repair beside it. Git 2.98, on ai-sandbox since this morning, writes a file `MERGE_LABELS` during a merge. attn did not know the file, so it refused to put away a worktree with a resolved stash conflict, and a landing from ai-sandbox that touched `attn-git` failed.
