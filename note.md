# A bot hears that its worker is open again, whichever delivery opened it

A bot can write to a worker that is closed, and attn opens the worker again. The answer to the bot was sometimes wrong. A session that closes also wakes its own mailbox. When that delivery ran after the bot's message was stored, it opened the worker first. The bot's own delivery then found a worker that was still starting, and named the reason that nothing could be typed yet. The message itself was never lost.

This made `TestAClosedWorkerOnAnOutpostComesBackThereForItsBotsMessage` fail once on main (run 52202413735).

```mermaid
sequenceDiagram
    participant C as Close of the worker
    participant B as Bot
    participant M as Worker's mailbox
    C->>M: wakes it, late
    B->>M: "also add an index" is stored
    M->>M: first delivery opens the worker
    B->>M: the bot's own delivery
    M-->>B: before: "the Claude Code mod is not connected"
    M-->>B: now: "reopened session 1a2b3c4d; the mail is delivered once it reads input"
```

The words are the ones that attn already uses when the bot's own delivery opens the worker. Codex workers got another wrong answer in the same moment ("target is not taking input right now"), and it is repaired too.

The new test holds the bot's message at a pause point after it is stored, lets another delivery open the worker, and holds the worker's start until the bot has its answer. It fails without the change for Claude and for Codex.
