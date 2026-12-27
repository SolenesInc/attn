# Unused Go tools are gone

Three Go programs and two commands that nothing starts any more are deleted: the remote-shell check, the test SSH server with the script that built it, the terminal-resize probe, and the `replay` and `spool` commands of attn's test history. Each lost its last caller in an earlier change.

Nothing in the product changes. `test-history` still captures, uploads, selects, explains and reports as before, and the history service still finds every function it imports.

The landing gate also stops looking for two folders that no longer exist. This is the first step of moving attn's tools to Blood: what nobody uses is removed before anything is moved.
