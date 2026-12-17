## Saved worktrees stay with their profile; a worktree in use is kept until asked

**Owner profile.** A saved worktree records the profile it belongs to when it is saved: the profile whose sessions worked there, or the profile that deleted it when none did. Only that profile sees its recovery details and can restore or discard it. Before, a profile with no session history at the path counted as allowed, so another profile could restore or discard a save. That included a worktree reached through a symlinked folder after a restart. A migration gives existing saves the single profile whose sessions worked at their path. A save with no such profile shows no details or actions to anyone. A delete that cannot read where profiles worked keeps the worktree instead of saving it without an owner.

**In use.** Deleting a worktree that open sessions work in is now refused as `in_use`, naming the sessions. A program working inside, such as a dev server, also keeps it. The app offers "Close sessions and delete", and the CLI offers `attn worktree delete --close-sessions <path>`. Before, a manual delete closed every session in the worktree and removed it from under any running program.

**Evidence.**
- `TestASavedWorktreeStaysWithTheProfileItWasSavedForAcrossARestart` fails on the previous main because the other profile restores both saves. It passes now.
- `TestADeleteKeepsAWorktreeAProgramWorksInUntilItStops` fails on the previous main because the worktree is deleted under a running `sleep`. It passes now.
- `TestADeleteKeepsAWorktreeSessionsWorkInUntilAskedToCloseThemAndKeepsADirtyOneEither` and the native wire test `a_worktree_a_session_works_in_is_kept_until_the_person_chooses_to_close_its_sessions` cover the new refusal.
