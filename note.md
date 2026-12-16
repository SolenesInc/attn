Three fixes to the worktree provider contract (worktree.capture / worktree.restore):

- A `rebuildable` entry with no `from` no longer lets a removal delete anything. A directory is dropped only when attn's shared ignored-file rule (`git.SortIgnored`) would drop it anyway. Before this, a plugin naming `notes/` could get `notes/secret.txt` deleted.
- A launch that finishes its planned worktree after a crash records the launch's worktree.create providers along with its after_create hooks. Before this, the provider dropped out of the list, and the next removal never asked it to save its setup.
- Capture records the sha256 of each file restore copies back from `from`. If the source changed by the time the worktree returns, the file comes back with the source's current bytes and the reopen warning names it. If the source is gone, the worktree stays saved and the error says so.

- Worktrees with a sparse index (`index.sparse` in config.worktree, which `git sparse-checkout init --cone --sparse-index` writes) are saved and restored. Before this, every one was kept. The restored index is made sparse again with `git sparse-checkout reapply`.

The plugin wire shape is unchanged. Each fix has a test that failed before it.
