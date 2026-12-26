Working out what a changed source tree is now takes about two seconds on a Mac instead of twenty or more. The build asks this question to stamp the daemon and the app with what they were built from.

The script that answers it started one program for every file in the tree to read it. One process now reads them all, and the old way remains for a machine without perl. Questions about the commit or the changed paths no longer read the tree at all, so a build reads it once for each product. The selected files and the hashed bytes are the same, so the fingerprint of a given tree does not change. A clean tree gains little.

| Product | Before | After |
|---|---|---|
| Daemon, one uncommitted change | 18.6, 21.5, 28.4 s | 1.6, 1.6, 2.6 s |
| App, one uncommitted change | 21.3, 30.8, 31.5 s | 1.5, 2.2, 2.6 s |

Measured on an Apple Silicon Mac at nice 19, on battery, beside another build, old and new run in turn.
