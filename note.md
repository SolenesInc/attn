An agent's work in one folder under `/tmp` no longer makes attn trust every other folder there.

attn trusts a folder when an agent of the profile already worked in the same repository. To find the repository, it looks up from the folder for a `.git`. It took any `.git` it met, also an empty folder that another program had left. Codex's sandbox does that in `/tmp` for a moment, and all of `/tmp` then counted as one repository.

Now attn skips a `.git` folder that has no `HEAD` file and keeps looking further up, as git does.

```text
/tmp/.git/         empty
/tmp/photos        an agent worked here
/tmp/invoices      a new launch here

before   repository of /tmp/invoices is /tmp   trusted, because of /tmp/photos
now      /tmp/invoices is in no repository     not trusted
```

The folder shown as an agent's repository follows the same rule.

Claude Code is the exception. It does stop at an empty `.git` and asks whether to trust the folder that holds it (measured with 2.1.358). attn has to predict that question before an automation starts Claude, so for Claude alone it still counts any `.git`. An automation there is refused with the folder to trust instead of hanging at Claude's question.

Two other lookups still take an empty `.git` for a repository: the one that groups recent folders in the launcher, and the one that decides whether a closed session's missing folder was a worktree.
