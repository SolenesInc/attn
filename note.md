# The comparison of the two session monitors now covers messages that an agent takes itself

attn can hand a message to an agent in two ways. It types the text into the terminal, or it gives the text to the agent's own channel, and the agent answers what it did with it: took it, holds it, or refused it. The test that compares the Go and the Rust session monitor had those answers in its recordings and never used them, so it compared only typed messages.

```mermaid
flowchart LR
  D[a message for an agent] --> Q{does its channel take it?}
  Q -->|took or holds it| P[placed, nothing is typed]
  Q -->|refused, or the user stopped the session| W[the message waits, with the reason]
  Q -->|no channel| T[typed into the terminal]
```

Before, every recorded message went down the last arrow. Now each goes where it went when it was recorded. For example, when the user has just stopped an agent, both monitors keep attn's message back and say that it waits 5 minutes at most.

With the answers in use, both monitors were compared again on all 524 recordings, and no fault turned up in the Rust one. A recorded answer that nobody asks for is now printed with the results, so this gap would show.

The same test could also miscount a file watcher that was just ending, about once in 12,000 replays of one script. It now waits for the watcher to end.
