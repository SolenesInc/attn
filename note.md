A landing on Linux no longer compiles again what the machine compiled a few minutes earlier.

After each landing, and for a new worktree when `main` has moved, the machine builds the newest `main` in the background. Until now it did that in a folder of its own, while the gate compiles in others. So the next gate built `main`'s changes a second time before it came to the landing. The background build now works in the gate's own folders: the debug daemon in the one for the tests, and `make check-rust` in the one for clippy.

```mermaid
flowchart LR
  M[main moves] --> B[background build]
  B -->|debug daemon| T[the gate's folder for tests]
  B -->|make check-rust| C[the gate's folder for clippy]
  B -->|crates to share| W[folder for new worktrees]
  T --> G[next gate compiles<br/>only the landing]
  C --> G
```

A gate always goes first. The build writes the number of its process group into the lock file of the folder it uses. A gate that wants the folder stops that group and gets the lock when the last of its processes has ended. The crates that were finished stay compiled.

The gate of 7ca0481c43 changed two files and took 344 s, because its folder was behind `main`. The same two steps on ai-sandbox:

| Step | Crates before | Crates now |
| --- | ---: | ---: |
| debug daemon and tests | 46 of `main`, then 31 of the landing | 33 |
| clippy | 47 of `main`, then 32 of the landing | 32 |

They now took 83 s beside each other, at a load of 18 to 33. Before, timed one after the other at a load of 38 to 50, they took 257 s for the daemon and tests and 137 s for clippy.

In six stops of a real build, at a load of 28 to 81, no process was left. In the five that were timed, the gate had the folder after 0.2 to 0.6 s. The daemon built after such stops is byte for byte the one built from nothing.

A gate that stops the build also ends its part for new worktrees. The next landing or new worktree starts it again.
