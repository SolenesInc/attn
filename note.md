The Rust daemon that will one day replace attn's Go daemon now knows what each agent program states about itself: its name, its logo, which launch options it takes, how fresh its terminal's signs of work stay, and how its chat starts.

Nothing in attn runs this yet. No app, package or release contains it, and the Go daemon does not call it. It lands early because the next parts of the conversion, the terminals and the check before a start, ask these facts.

The facts live in a new crate, `rust/attn-adapters`, which will also hold how attn starts, resumes and listens to Claude Code, Codex and OpenCode.

```mermaid
flowchart LR
  chatdef["chat definitions: Claude, Codex, agy, OpenCode, Pi, attnx"] --> facts["builtinfacts"]
  terminal["terminal facts: Claude, Codex, OpenCode"] --> facts
  facts -.->|"will ask"| later["terminals, preflight"]
```

Go prints every answer to a file, for each harness, kind of session and context window, and a Rust test compares its own answers with it. When a fact changes in Go, that Go test fails until the file is written again, and then the Rust test fails until it agrees.
