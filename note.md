# The Rust daemon can now run Git and read GitHub

Nothing changes in the app yet. The Go daemon still does this work, and no package carries the Rust. This landing gives the Rust daemon the code it needs to take over: running Git, saving and restoring checkouts, finding clones, reading pull requests and their readiness, and deciding which folders an agent may trust.

Both languages are held to one set of recorded answers. The Go tests run each scenario on repositories they make, write down what Go answered, and fail when that changes. The Rust tests run the same scenarios and must give the same answers.

```mermaid
flowchart LR
  S[Scenario: commands that build a repository, then calls] --> G[Go package]
  S --> R[Rust crate attn-git]
  G -->|writes with -update, then checks| A[(Recorded answers)]
  A -->|checks| R
```

One scenario, as an example: a worktree has a build folder in which one file cannot be deleted. attn saves the checkout and starts to remove it. Go deletes what it can, names the file that blocked it, and puts the checkout back. The first Rust version stopped at the first file and named only the folder. The recorded answer now guards that.

GitHub is played by a server inside the tests, so nothing is sent to it.

Where Rust differs on purpose:

- **It talks HTTP/1.1 to GitHub.** Go uses HTTP/2 when offered. With the Rust library, a kept HTTP/2 connection could make a failing request repeat without end, and a reset connection could not be recognized. Over HTTP/1.1 both work as in Go. The cost is a few more connections.
- **It sends the token to fewer places.** When GitHub redirects to another port or a subdomain, Go passes the token on and Rust does not.
- **A redirected merge stays a merge.** On an old-style redirect, Go turns the merge into a read and reports success.

The crate's `lib.rs` lists every difference.
