The nightly check on macOS now also runs the seven tests that only **attnsync** has, the new sync of the Notebook that attn's tests use so far. Nothing changes for anybody who runs attn.

These seven cover what happens when things go wrong: the sync engine crashes and the daemon says so, two machines have different engines and refuse to sync, a machine dies in the middle of a move of the home, or a move cannot go through. They ran on Linux on every push. On macOS only a chosen list of tests runs, and their two files were missing from it, so the green step there said less than it seemed to.

They pass on Linux with the changed list. The next nightly run shows whether they pass on macOS.
