When a bot's background command finishes, the bot starts working again by itself. If the first thing it then did was send the user a message with `say`, attn usually refused: "The turn this belongs to has ended, so nothing was sent." The message now reaches the chat.

This concerns bots whose chat shows only what they send, where `say` is how a bot speaks to the user.

A bot reaches attn by two ways. What it writes goes through a pipe to the harness host, the process that runs each chat's agent and keeps a journal file of its output. attn's daemon reads the journal and puts it in the chat log. A call such as `say` goes straight to the daemon over HTTP. When a user's message starts a run, attn opens the run itself. When the bot starts one, the run opens only once its first output is in the log, and the call often got there first.

Now the call waits for the output that the bot wrote before it:

```mermaid
sequenceDiagram
    participant B as Bot
    participant H as Harness host
    participant D as Daemon
    participant L as Chat log
    B->>H: first output of its own run
    B->>D: say "The build is done."
    D->>H: journal what the bot has written
    H-->>D: done
    D->>L: wait until the log has the journal up to here
    Note over L: the run is open
    D->>L: put the message in that run
```

The place in the journal decides, not a time. A `say` after a run that really ended is still refused with the same words, and a message is never put into another run.

The same wait covers the card that `ask` or `attn chat place` puts in the chat, and `attn routine report`. Before, a question asked first in such a run did not count as the bot's word there, so its closing text also showed as a message.

With stand-in agents, 20 runs each that the bot started by itself, `say` refused:

| Chat | Before | After |
| --- | --- | --- |
| Claude Code | 19 of 20 | 0 of 20 |
| attnx | 18 of 20 | 0 of 20 |

Codex chats are unchanged: attn opens no run for work that Codex starts without a prompt, so `say` is still refused there. Whether Codex ever starts such work is not known.

A harness host keeps running across an update of attn. For a bot that still runs on an older one, the daemon can wait only for what the journal already holds, so a small gap stays until that bot's agent starts again.
