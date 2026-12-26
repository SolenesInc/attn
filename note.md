# Practise the change to the Rust daemon with git worktrees

attn's daemon is being rebuilt in Rust, and `scripts/switch-practice.sh` practises the day of the change on a made-up home: Go, Rust, Go again, Rust again. Until now that home had no git repository. People work in git worktrees all day, so the practice now does too. Nothing changes for a person who uses attn.

An agent works in one worktree through the whole practice. It has a commit, and also staged, unstaged, deleted and new files that nobody committed. After every change of the daemon and every kill, each of these files must be the same byte for byte, git must describe them the same way, and the agent must still answer.

The other worktrees go from one daemon to the next:

```mermaid
sequenceDiagram
  participant G as Go daemon
  participant R as Rust daemon
  G->>G: an agent starts in worktree A, another in worktree B
  G->>G: delete A with unfinished changes in it, attn saves them
  Note over G,R: the daemon changes
  R->>R: list and delete B, which Go made
  R->>R: restore A, which Go saved: the unfinished changes are back
  R->>R: make two of its own for the next daemon
```

The same happens on the way back, from Rust to Go. So a worktree that one daemon saved never depends on that daemon to come back.
