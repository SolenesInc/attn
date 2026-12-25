# What you sent right before closing attn is kept

Answer an ask and close the window at once: the answer now reaches the agent. The same goes for the last words typed into a document. Before, attn could drop them without saying so.

The app talks to the daemon, the background process that keeps attn's state, over one connection. The daemon reads the messages as they arrive and queues them, then carries them out one by one. When the connection ended, it let go of the app at once and skipped whatever was still queued. An answer sent while the daemon was busy with an earlier message was lost.

Now the app leaves only after its last message was carried out:

```mermaid
sequenceDiagram
    participant App
    participant Queue as Daemon: arrived messages
    participant Work as Daemon: carries them out
    App->>Queue: open a document
    App->>Queue: answer the ask
    App--xQueue: closes
    Queue->>Work: open a document
    Queue->>Work: answer the ask
    Note over Work: before: skipped, now: saved
    Work->>Work: let go of the app's documents, terminals and watches
```

Replies to an app that has gone are still thrown away, because nobody is there to read them.

One kind of message is still skipped: whatever follows a refused greeting. An app proves with its first message that it belongs to this daemon. When the daemon refuses it, nothing that the app sent behind it may run.
