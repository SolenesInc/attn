The Go daemon is gone from the repository. Nothing changes for anyone who runs attn: every build already carries the Rust daemon in `rust/attnd`. What changes is for people and agents who work on attn. There is one daemon to read, and `internal/daemon` and `cmd/attnd` now hold tests only.

About 294,000 lines went: the daemon, every Go declaration that nothing else reached, the tests that judged only that code, and the four lints that read it.

**What stays in Go, and what it is for**

```mermaid
flowchart LR
  subgraph Go
    T[Tests in cmd/attnd, internal/daemon,<br/>internal/bridge, internal/ptybackend]
    G[Generators and migration tools]
    P[attn-ingest, attn-notebook-sync,<br/>prompt-editor, release-train]
    S[Harness adapters and the<br/>Claude SDK port]
  end
  T -->|start and judge| R[Rust daemon and PTY host]
  G -->|write| W[Wire types, schema, docs]
  S -->|read by the harness table generator<br/>and the weekly SDK check| W
```

The harness adapters and the Go port of the Claude SDK are next to go. The harness table in the guide is still generated from them.

**Tests of the PTY host.** The program that holds terminals across daemon restarts was partly tested through the Go daemon's client. Those tests now go through the Rust one, so `scripts/test-go.sh` builds two small Rust drivers when `internal/bridge` or `internal/ptybackend` is among the packages.

**What has no test any more.** Go tests ran some old SQL migrations over made-up rows. They needed the Go store to read the result, so they left with it. The SQL files themselves cannot change: `make check-migrations` refuses an edit of a merged migration.
