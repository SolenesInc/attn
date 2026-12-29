A test that checks what happens when you delete a profile while a delegation is still making its worktree works again. It had been waiting for good.

The test holds git back at the moment it makes the worktree. Since the last landing, attn locks a delegation's new worktree while git makes it, so that a delegation can go on in that worktree after the daemon was stopped. That added a lock option to the git command, and the test compared the whole command. It now recognises the command by its end: the branch, the folder and the commit. Nothing changes for a person using attn.
