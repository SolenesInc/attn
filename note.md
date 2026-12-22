Eight more daemon tests now run against a real `attnd` process or as package tests, so nothing in the suite hooks into the daemon object any more. The hooks go with them: the ssh and bridge overrides, the garden clock, and the `daemon-store-closing` pause point. Nothing changes for users.

The OpenCode half of the "plugin disabled with no app connected" test is gone because it passed with the feature removed.
