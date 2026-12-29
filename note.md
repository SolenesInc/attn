Two tests of the home's update no longer hang for 20 minutes and turn `main` red.

Test worlds imitate SSH: what a home sends to another machine runs in a shell on the same computer, and closing the link kills that shell. The command is a shell inside a shell. bash turns itself into the inner command, so the kill reached it. dash, the `sh` of CI's Ubuntu, starts the inner command as a child, so only the outer shell died.

```mermaid
flowchart LR
  L[Test closes the link] -->|before: kills| S[outer sh]
  S --> B["attn _bridge"]
  L -->|now: kills the group| G[outer sh and attn _bridge]
  B -->|holds its output open| W[Cleanup waits forever]
```

The command left behind was `attn _bridge`, which was asking a daemon for its health just after the cleanup had ended that daemon. It gives up after 5 seconds, but in these tests that limit runs on a clock that only the test moves, and nobody moves it during a cleanup. The limit moved to that clock in 638366b0cf, which is when the hang began.

attn itself was not at fault. On a real machine the clock runs, so a `_bridge` whose link closed at that moment ends by itself. A daemon that `_bridge` started has a session of its own, so it still outlives the link here, as it does on a real machine.
