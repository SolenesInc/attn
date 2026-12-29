# Cleanup views act only on the machine and profile they show

Two places could act on, or show, worktrees of the wrong owner.

| Where | Before | Now |
|---|---|---|
| Worktrees tab, opened from an outpost's cleanup warning | Saved rows offered Restore, Discard and Finish removal, and the home did them. Finish removal could delete the home's worktree at the same path when it was clean and unused | An outpost's saved worktrees are not listed |
| The same tab, with a delete on the home still running | The home's refusal showed on the outpost's row of the same path | The answer is dropped |
| Open cleanup warning, after a profile switch during Keep all | The first profile's worktrees came into the second one's warning, and Keep all and Undo stayed disabled (a debug build crashed) | An answer counts only for the profile that asked |

Four new app tests show each case. They fail without the change.
