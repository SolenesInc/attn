One test no longer fails now and then: it checks that attn writes a note on a seed when it removes that seed's worktree.

attn removes the worktree first, and a saved job then writes the note, so that stopping the daemon between the two cannot lose it. The test looked for the note as soon as the removal showed in the cleanup log. It now waits until the background jobs are done. Nothing changes for a person using attn.
