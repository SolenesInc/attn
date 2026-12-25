The Builders who convert the daemon to Rust can now find what repositories needs from them in their own feature's directory. Nothing changes for you: attn still runs the Go daemon.

Before, the repositories code kept its stand-ins for other features in one file of its own, because it landed before each feature had a place:

```mermaid
flowchart LR
  subgraph before
    r1[repositories] --> e["one file of stand-ins"]
  end
  subgraph after
    r2[repositories] --> g[garden] & a[inbox] & p[plugins] & m[machines] & c[crew] & s[sessions]
  end
```

A stand-in answers as Go does when there is nothing there, or refuses. For example, asking which seeds were worked on in a worktree is refused, so the Rust daemon still removes no worktree.

One part is real now: when the Rust daemon deletes a worktree, it ends the terminals in it and closes their sessions, as Go does. It also keeps the warnings that the app shows when it connects, such as a missing `gh`.
