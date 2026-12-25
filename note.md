# The Go and the Rust daemon answer alike again

The comparison of the two daemons was red on `main` since `1ba9bda346`.

| Test | Why it failed | Now |
|---|---|---|
| A command finds its caller | The Rust daemon was built without its snapshot format, so it called every recovered terminal outdated | The build store gives it the format, as it does for the terminal host |
| A restart cuts a launch at its terminal | The test still expected a failed launch, but the Rust daemon now goes on with it, as Go does | The test expects the launch to finish on its worktree's branch |

The Rust daemon is in no app, package or release.
