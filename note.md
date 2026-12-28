The two Linux machines that run landing builds, landing-runner and attn-linux, get a newer version of mbx, the cache that lets worktrees share compiled Rust crates.

We run our own version of mbx: an official release with a few repairs on top. The official 2.6.1 now has its own repair for two of the faults we had repaired, where a worktree could compile with files of another worktree, or keep old code after a build of one package. Our version is now that release plus the repairs it still lacks. The Mac, ai-sandbox and oma already use it.

A landing on either machine uses the new version once the machine is provisioned again.
