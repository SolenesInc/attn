# Commands that remove something refuse arguments they do not know

`attn worktree delete <path> --help` deleted the worktree. The command stopped reading at the path and ignored the rest, so a request for help, a mistyped flag or a second path was dropped and the command ran. The checks of the product map found the same fault in `attn doc`, which is fixed already.

| You type | Before | Now |
| --- | --- | --- |
| `attn worktree delete shop--old --help` | deletes the worktree | prints the help |
| `attn worktree delete shop--old shop--new` | deletes the first, says nothing about the second | refuses, and deletes neither |
| `attn worktree delete shop--old --close-sessions` | ignores the flag | closes the sessions and deletes |
| `attn worktree delete "$UNSET"` | means the current folder | prints the usage |
| `attn db restore --dry-run` | tries to restore a file named `--dry-run` | refuses the flag |

This holds for `worktree delete`, `restore`, `discard`, `keep`, `unkeep` and `refresh`, and for `enrollment leave`, `home rollback` and `db restore`. A test runs each of them with `--help`, `-h`, an unknown flag and an extra word, and checks that nothing changed.

Two test repairs come along. The test that shortcuts stay quiet behind a module's confirmation passed even with the palette open, and now fails then. Tests run `attn` in their own home, so no command of a test can reach the checkout.
