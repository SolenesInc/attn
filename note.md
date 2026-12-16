**Get a removed worktree back, and remove a dirty one without losing its changes.**

- `attn worktree list` now shows, under each repository, the worktrees attn saved to local Git when it removed them, and when the sweep next looks at each live worktree.
- `attn worktree restore <path>` puts a saved worktree back without a session. It refuses, and keeps the save, while the branch is checked out elsewhere (it names that checkout), after the branch has moved, or when the path is taken.
- `attn worktree delete` on a dirty worktree is refused. The refusal lists the files and bytes that saving would write into the repository's local Git, plus a token. `delete --save-changes <token>` saves exactly those changes. If anything changed since the refusal, the token no longer matches and attn refuses again.
- Recovery details, file lists and these actions go only to a profile whose sessions worked in the worktree. Other profiles see only that it is saved.
- `attn worktree preview` streams which worktree it is reading, since that can take minutes. The app's preview stops when the app disconnects.
- The new machine setting `worktree_sweep_dirty_enabled` is off, and nothing reads it yet: a later slice of the idle-worktree plan lets the sweep save dirty worktrees behind it.

```
delete dirty ─► refused + {files, bytes, token}
delete --save-changes token ─► recheck the changes ─┬─ same    ─► save to refs/attn/worktrees/<gen>, remove
                                                    └─ changed ─► refused + new token
restore ─► branch free and unmoved? ─► checkout back, staged changes staged
```

CLI output from a non-production instance: a saved row, a refused restore naming the other checkout, a dirty preview, a stale token, then save and restore.
