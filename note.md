The daemon now refuses, before landing, code that starts an agent in a folder nobody looked at, or that looks for another machine's saved path on this machine's disk.

A terminal starts only with the proof that attn looked at its folder, and a small check in `make check-rust` finds saved paths that reach this machine's files without a stated reason. Background work started through tokio's `LocalRuntime`, which a stop would not wait for, is refused too.

One place changed: terminals that an agent's adapter starts used a separate, weaker look at their folder, and now use the same one as every other start. Nothing a person sees changes.
