When several messages are already waiting in a prompt stream, attn's Claude SDK ports now take them all at once, as Anthropic's SDK does. Before, they took them one at a time.

That gap let a fast reply slip in. If Claude Code finished a turn between the first and second message, the port handed the caller a result that Anthropic's SDK would not have shown. On a busy machine this made the replay test `turns/control-item-in-prompt-stream` fail now and then.

```mermaid
sequenceDiagram
  participant S as Prompt stream
  participant P as Port
  participant C as Claude Code
  participant U as Caller
  Note over S,U: Before
  S->>P: first message
  P->>C: first message
  C->>P: result
  P->>U: extra result
  S->>P: second message
  Note over S,U: Now
  S->>P: both waiting messages
  P->>C: both messages
  C->>P: result
```

Only messages that are ready together are grouped. A message that arrives later still comes on its own, so a result that lands before it still reaches the caller. The Go and Rust ports both changed, and so did the test drivers that feed them, which now hand over messages the way the reference driver queues them.
