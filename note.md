All 45 features of attn's product map now have the new form: a short card to read, and a file of checks that run. The map tells an agent every way into a feature, how the feature differs by platform or setting, and its traps. Worktrees was the last one.

| | Before | Now |
| --- | --- | --- |
| Worktrees is | one long page with steps for an agent to follow | a card of about one and a half screens, and 24 checks |
| A step that went wrong | misled the next agent that read it | fails in the next run |

```
$ drive worktrees
worktrees
  ✓ A cleanup pass removes an idle worktree that nothing holds, keeps the others, and says why for each
  ✓ The switch for unfinished changes lets cleanup save those changes, and restoring the worktree puts them back as they were
  …
```

The instructions for the older long form are gone from the guidance, and `check-agent-docs` now refuses a feature card that has no checks beside it.

Turning Worktrees into checks found two faults in attn, which are on the card or in the fault list and are not fixed here: `attn worktree delete` says "deleted" for a path that does not exist, and the help of `attn worktree refresh` does not say that it also removes worktrees.
