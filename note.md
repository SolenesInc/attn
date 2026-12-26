An empty `.git` folder left in `/tmp` by another program no longer confuses two more parts of attn.

- **Reopening a session whose worktree is gone.** attn could answer "it was not a worktree attn can put back" when an empty `.git` was above the lost folder. Now it names the real reason, such as a detached HEAD that git still has registered there, or puts the worktree back.
- **Recent folders in the launcher.** Every recent folder under `/tmp` was marked as part of one repository at `/tmp`. Now each is a plain folder.

```text
/tmp/.git/           empty
/tmp/tender          a worktree that was removed, with a detached HEAD git still knows

before   it was not a worktree attn can put back
now      a detached HEAD registered at /tmp/tender
```

Both parts looked up for a `.git` with code of their own. They now ask the same function that folder trust uses, which skips a `.git` folder without a `HEAD` since a576d53db6.
