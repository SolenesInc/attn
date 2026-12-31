Persistence failures in the Rust daemon and store no longer vanish behind `let _ =` bindings, and a new policy check keeps silent persistence drops from coming back.

When a live block document reloads after changing on disk, the daemon now saves the next sidecar revision to SQLite before advancing the document's in-memory revision. If that save fails, the daemon restores the document's previous in-memory state and propagates the error instead of moving the revision forward ahead of the database. That keeps open clients from applying edits against an unsaved revision or leaving the reload stuck at the old revision after SQLite recovers.

How a failed sidecar save behaves on reload:

```mermaid
flowchart LR
    Disk["File changes on disk"] --> Reload["Reload backing content"]
    Reload --> Save["Save sidecar at rev + 1"]
    Save -->|ok| Commit["Advance in-memory rev and notify clients"]
    Save -->|err| Rollback["Restore prior doc, hash, and sidecar; keep old rev"]
    Rollback --> Propagate["Return error so next reload retries cleanly"]
```

Other silent drops across the store and daemon now propagate or log cleanly: SQLite row-scan errors in session and terminal-view lookups, expired phone pause and push-bell purges, database restore rollback renames, plugin uninstall state updates, saved worktree recovery writes, session succession closes, brout config clears, delegation progress writes, and automation output notes.

To keep new silent drops out without turning on noisy workspace-wide `let_underscore_must_use` warnings across hundreds of channel sends, string formatting writes, and temp-file cleanups, `make check-rust` now runs a targeted Blood checker (`blood/silentdrops`). It scans production Rust files in ~0.3 s warm and refuses `let _ =` on named SQLite, store, and file-write or rename APIs while allowing channels, `fmt::Write`, temp cleanup, `store.close()`, and error-propagating `?` statements.

Example check refusal:

```text
silentdrops: rust/example/src/lib.rs:4: banned `let _ =` drop on `self.store.`: let _ = self.store.forget_saved_checkout(&id).await;
  Propagate persistence errors with `?` or log them explicitly instead of `let _ =`.
```

Building attn still does not require Blood; only `make check-rust` and `make check-blood` run it, and the macOS crates workflow now installs the same pinned Blood toolchain as the Linux nightly workflow before running `make check-rust`.
