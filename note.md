# Eleven of attnd's unit tests now live in attn-git

A landing compiles the whole daemon twice: once as the program and once for the unit tests inside it. This is the first of several landings that move those tests, with the code they test, into the crates below. Once none is left, the second compile goes away.

Moved to `attn-git`: how git commands take turns, how automatic cleanup gives way to people, how failures of git are named, clearing the folder that a clone goes to, and removing the native build caches of checkouts that are gone.

Nothing behaves differently. Every moved test has the same name and the same body as before.
