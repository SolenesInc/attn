The Rust version of the daemon can now keep chats, draw a chat's timeline, decide whether an agent is working or waits for you, and run small headless model tasks. The daemon that everyone runs is still the Go one, and no app or release contains any of this.

attn's daemon is being converted from Go to Rust package by package. This landing brings six packages into one crate, `rust/attn-harness`:

```mermaid
flowchart LR
  agent["Agent program<br/>Claude Code, Codex, …"] --> adapter["Adapter<br/>(converted later)"]
  adapter <-->|"harness: the two traits"| daemon["Daemon<br/>(converted later)"]
  adapter --> chatlog["chatlog<br/>chatlog.db"]
  chatlog --> timeline["timeline<br/>rows and changes for a screen"]
  daemon --> sessionstate["sessionstate<br/>working, waiting, idle"]
  daemon --> attention["attention<br/>does this need you?"]
  attention --> headless["headless<br/>one model call in a process group"]
```

**Chats move between the two daemons.** Both use the same database file and the same schema. To check it, 65 chats were cut in half: Go wrote the first half and Rust continued the file, then the other way round. Every answer and every stored row matched what Go alone produces. Another 400 random chats matched whole, down to the order of the changes sent to a screen. That comparison found one mistake, in the order of changes when a row arrives between others.

**The seam for agent programs is new.** In Go, the daemon and an adapter call each other through two interfaces. In Rust these are two traits, and each method that waits for a file, the store or a process is a future. A future can be dropped halfway, which a Go call cannot, so the traits ask callers to await each call to its end and to stop it through its context.

**One thing runs already:** the Rust test daemon now decides a shell's state with the full rules instead of a shortened copy.

What the crate leaves out, and what happens instead, is in `rust/attn-harness/LEFT_OUT.md`.
