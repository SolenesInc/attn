# Test runs no longer leave terminal hosts running

A run of attn's tests now ends with none of its terminal hosts alive, whether the run passed, failed, timed out or was killed.

A terminal host is the process that keeps terminals and chat agents running while the daemon restarts. In the product it is meant to outlive the daemon, so a test that starts one has to stop it. Leftover hosts sat in finished worktrees, and disk cleanup skips a checkout that a process still runs in. On one development machine that kept about 156 GB of old build output.

Hosts were left in two ways. One test never stopped its host. And a test process that timed out or was killed never reached any of its cleanup steps, so every host it had started stayed.

```mermaid
flowchart LR
  T[Test process] -->|starts| D[Daemon]
  D -->|starts| H[Terminal host]
  T -->|names each test folder through a pipe| W[Watcher]
  T -->|test ends: asks the host to shut down| H
  W -->|test process dies: stops the daemon, then the host| H
```

Each Go test that runs a real host now gets its folder from one helper. When the test ends, the helper asks the hosts in that folder to shut down, then removes the folder. The helper also starts a small watcher, one per test process. The watcher holds the reading end of a pipe, and the system closes that pipe when the test process dies for any reason. The watcher then stops what still runs from the folders it was told about and removes them.

The Rust tests of the host had a smaller version of the same gap: a failed test skipped its cleanup. They now have a watcher of their own. The product is unchanged, so hosts still survive a daemon restart.
