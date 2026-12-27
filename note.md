When you go back to an earlier message in a Claude Code chat, the turns after it leave the conversation, and Claude knows nothing of them any more. Often you want it to know one thing: what you already tried. You can now press **Keep a summary** before you send. Claude writes a short note about the turns that leave, you edit it or remove it, and it goes to Claude with your new message.

In this recording, look at the card over the composer: it appears while Claude writes, the text can be edited, and the line in the chat keeps what Claude was told.

![A chat goes back with a summary](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5f56b4e9052404fe36c80fd49a50ba5504ccd334fd05092fbe7c1b651750c238.mp4)

Here is the same step without a summary, which works as before:

![A chat goes back without a summary](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b43d17784bb5d1c2ba6f263cb33fe65d6755d02959c2ef90fe4bbe59230d8520.mp4)

Going back is still behind the experimental setting `chat_go_back_enabled`, which is off by default.

## How it works

The daemon asks the Claude that already runs the chat, through a request Claude Code has for a question beside the conversation. That Claude has read all the turns, so nearly everything it needs comes from its prompt cache. A summary took 2 to 3 seconds in live chats, and 98% of its input was cached in the one we measured. The question and the answer never enter the conversation.

```mermaid
sequenceDiagram
    participant You
    participant App
    participant Daemon
    participant Claude
    You->>App: Go back to a message, press Keep a summary
    App->>Daemon: chat_note, naming the message
    Daemon->>Claude: a question beside the conversation
    Claude-->>Daemon: the summary
    Daemon-->>App: the summary, to edit
    You->>App: Send
    App->>Daemon: chat_send with the point and the summary
    Daemon->>Claude: the conversation up to that point, then the summary and your message
```

Here is one real case. You asked for a faster parser, Claude tried two ways, and both failed. You go back to your first message and write "try it without a cache". Without a summary, Claude may try the same two ways again. With one, it reads what both attempts showed, with their numbers, right before your new words.

If the turns come back with **Bring back**, each side keeps its own summary: the line shows what the Claude of the turns below it was told.

## Where it ends

- A summary that is still being written stops when you send a message, press Stop, ask for another, or when the daemon restarts. The app then says why there is none, and going back works without it.
- Only Claude Code writes summaries so far. In other chats the button does not show. Codex, OpenCode and Pi follow.
- When you go back to the very first message, Claude starts a new session, and the cost of that summary is missing from the chat's total.

The line of a go-back also has a new field, `said`: how the replaced message began. Nothing draws it yet. The next look of that line, planned in seed `s-t0xqm1`, names the message with it.
