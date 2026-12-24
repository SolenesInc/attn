attn's Go port of the Claude Agent SDK now always sends the first prompt, also when Claude Code fails at the same moment.

The port starts Claude Code, tells it which session it serves, and sends it the prompt. A session can start in two ways: directly, or by claiming a Claude Code that was started ahead of time. In both, the port could read a line from Claude Code just before it sent the prompt. When that line ended the session, the prompt was never written. Anthropic's SDK sends both in one go, so nothing can come between them.

Before:

```mermaid
sequenceDiagram
  participant P as Port
  participant C as Claude Code
  P->>C: claim this session
  C->>P: refused
  Note over P: the session ends
  Note over P: the prompt is dropped
```

Now:

```mermaid
sequenceDiagram
  participant P as Port
  participant C as Claude Code
  P->>C: claim this session, then the prompt
  C->>P: refused
  Note over P: the session ends, as in the SDK
```

A claim and its prompt are now one step. A direct start sends the prompt before it begins to read what Claude Code writes.

Nobody using attn lost work to this. The session fails in both cases, and attn then runs the call again on a new Claude Code. The gap was a difference from the SDK, and it could make one of the parity checks fail once in a while. The Rust port already has the same fix.

A prompt that arrives as a stream of messages is still sent on its own, after the claim.
