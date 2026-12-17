Saved worktrees that ended up with no owner can be restored and discarded again, including ones already saved: the profiles whose sessions worked there get them, or every profile when none did. This happens when the sweep removes a worktree nobody worked in, or a shell that names no profile deletes one.

Deleting a worktree no longer shows or closes another profile's sessions. A session of another profile now keeps the worktree, even with `--close-sessions`; close it from its own profile.
