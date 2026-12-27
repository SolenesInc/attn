`make build` and every `make` goal for a throwaway instance now compile the daemon, `attnd`, in debug form, in the worktree's own `rust/target`. They share compiled crates with every other worktree, as a plain `cargo build` does, and wait in no queue. Production installs, the Linux programs for outposts and releases compile release, as before. A caller that names a profile itself, as the landing runner and CI do, builds through the store and takes its turn as before. `ATTN_RUST_ATTND_PROFILE=release` asks for release on an instance, and a speed check needs it.

```mermaid
flowchart TD
  make["make build INSTANCE=x"] --> held{"build store<br/>holds this source?"}
  held -->|yes| take["copy that program"]
  held -->|no| here["cargo in rust/target<br/>crates shared through mbx"]
```

A program built this way stays in its worktree. The store does not keep it.

The Notebook sync program, which `attnd` carries inside it, moved out of `rust/target` for these builds. Inside it, mbx would not cache `attnd` and compiled it from nothing after every edit.

| New worktree on ai-sandbox, other agents building | Time |
| --- | --- |
| First `make build`, attn's crates already compiled on the machine | 218 s |
| First `make build`, `main` had just changed the protocol crate | about 7 min |
| `make build` after a one-function edit | 25 s |
| The same edit with the sync program inside `rust/target` | 222 s |

One boundary: builds where the Makefile chose debug no longer take turns, so several agents building at once use memory side by side, as their tests already do.
