# The gate on a Mac stops waiting for macOS to check its small test scripts

macOS checks each newly written program before its first start, one program at a time. Every Go test process wrote its own copy of a small login-shell script, and every test world wrote its own `dscl`, `ssh`, `uname`, `busctl` and a stub of the terminal host. While a landing starts its test programs, a new script waited up to 72 s.

The plays of agent chats in Rust did the same with their agent script.

Three limits broke on that. The daemon gives the login shell 10 s. And the first look at an outpost starts three such scripts one after the other, inside a test's guard of 60 s. A play waits 20 s for its agent. That is why landings that run the daemon's tests failed on the Mac.

```mermaid
flowchart LR
  subgraph before
    P1[test process 1] --> S1[own script] --> X[macOS checks each one, in a queue]
    P2[test process 2] --> S2[own script] --> X
  end
  subgraph now
    Q1[test process 1] --> K[one kept script]
    Q2[test process 2] --> K
    K --> Y[macOS checked it once]
  end
```

Each script now lies once in the user's cache folder, under the hash of its content, and stays between runs. Each test world and each play links to it.

| first start on a quiet Mac | seconds |
|---|---|
| a new script | 0.24 to 0.32 |
| a new copy of a script that ran before | 0.10 |
| a new link to a script that ran before | 0.003 |

Beside a gate on the Mac, the kept login shell started in 0.01 to 0.03 s after its first start, and a newly written script in 0.2 to 48 s.

**`go vet` no longer fails after a worktree is removed.** The Go build cache is shared by all worktrees, and it names cgo files in the worktree that compiled them first. One check of `go vet` reads those files, so it failed everywhere once that worktree was gone. It now runs on its own over the eight packages that use cgo: 10 s more in a new worktree, 0.2 s after that.

No limit, retry or assertion changed. Only test code and the Makefile changed.
