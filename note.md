The Rust version of attn's background program, `attnd`, can now run its commands as well as its daemon: `pr wait-ready`, `update`, `plugin`, `db`, `bus`, `doc`, `debug`, `instance`, `prompts` and the ones that the app, the installer and an outpost start. Nothing you use changes. No app, package or release carries this program, and it refuses to touch a real attn until one does.

To check that both programs act alike, a new script runs each of them with the same arguments in its own throwaway home. It compares what they print, how they end, and every file they leave:

```
$ bash scripts/attnd-compare/run.sh
972 cases, 0 with a problem
```

In 12 of the cases the two differ on purpose. Each of these gives its reason and says what the Rust program must answer. For example, Go's `instance clean` on a copied data folder ends the terminals of the folder it was copied from, and the Rust one refuses. `rust/attnd/LEFT_OUT.md` lists every difference.

The Rust daemon does not serve everything yet, so many end-to-end tests could not judge the commands. These tests can now mix the two programs:

```mermaid
flowchart LR
  T[End-to-end test] -->|runs a command| R[Rust attnd]
  T -->|starts the daemon| G[Go attnd]
  R <-->|socket and port| G
```

77 more tests now run on the Rust program, 53 of them in this mix.

Two faults came up on the way. The test harness handed its network listener to child processes in a way that made it block, which froze a Rust daemon that already used it. And a test that kills "the only" script process ran beside tests that start their own, and now runs alone.
