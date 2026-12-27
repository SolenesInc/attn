The Go code that knew each agent program (Claude Code, Codex, OpenCode, the chat harnesses) is gone. Nothing changes for anyone who runs attn. The Rust daemon has its own in `rust/attn-adapters` and `rust/attn-chats`, and the Go one had only two uses left: its own tests, and the table of harnesses in the guide.

```mermaid
flowchart LR
  subgraph Before
    A[Go adapters] -->|scripts/harnessdoc| B[harness table in the guide]
    C[Rust adapters] --> D[daemon]
  end
  subgraph After
    E[Rust adapters] --> F[daemon]
    E -->|test in attn-chats| G[harness table in the guide]
  end
```

**The harness table.** A test in `attn-chats` renders it from the harnesses the daemon really offers, and fails when the page differs. `make harness-table` writes the page. The Rust and the Go wrote the same bytes.

**The harness lint.** `make lint-harness` now reads only `pty-host/`, `native/`, `cli/` and `mobile/`. Its other half read the Go daemon. No lint has read the Rust daemon for harness names so far, so review holds that rule, as `docs/internal/harness-contract.md` now says.

**"Not converted yet".** The daemon had a way to refuse commands that Rust did not serve yet, and each crate had a `LEFT_OUT.md` with its differences from Go. Every command is served, so both are gone. A command sent over the wrong connection is still refused, with other words.
