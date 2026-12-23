**A reply written just before attn restarts now gets its verdict.** If the daemon, on this machine or on an outpost, restarted before it had judged an agent's last reply, the session stayed idle for good and never came up as waiting for you. attn now stores the time up to which each session's replies were judged, and after a restart it asks once about a reply written since then, however long the restart took.

- A reply that already had a verdict is not judged again. A restart shorter than 5 s used to ask a second time; it no longer does.
- Codex sessions lost the verdict the same way, and get it too.
- A conversation started on an outpost while its home is away keeps its state, its turn and its verdict through a restart of the outpost.

A session whose last verdict came before this version has no stored time. It keeps the old rule until its next verdict.
