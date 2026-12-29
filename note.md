# A bot can write to another bot, and it wakes

Say you have two bots: Iris finds you a flat, and Ledger looks after your money. You ask Iris "Can we afford Mill Lane 12?". Iris can now ask Ledger itself, get the answer, and tell you what it means. Bots are still an experiment, behind the setting `bots_enabled`.

Before this, a bot could only leave a message in another bot's inbox, and you saw nothing of it.

## What happens to a message

The bot writes with a new command, `bot_msg`, which only a bot's own chat has. attn first saves the message, then puts it in the other bot's chat as a note, which wakes that bot. If that bot is in the middle of a turn, the note waits until the turn ends. The answer goes the same way back.

```mermaid
sequenceDiagram
    participant Iris as Iris's chat
    participant attn as attn's daemon
    participant Ledger as Ledger's chat
    Iris->>attn: bot_msg: What can a home cost a month?
    attn->>attn: save the message
    attn->>Ledger: note with the whole text, wakes Ledger
    Ledger->>attn: bot_msg, as an answer to that message
    attn->>Iris: note with the answer, wakes Iris
    Note over attn,Ledger: If Ledger cannot start
    attn->>Iris: note that says so, and why
    attn->>Ledger: the same message, once Ledger starts
```

Ledger reads this:

```
<attn-note kind="bot-message" from="Iris" message="bm-h4j8mx" answer="wanted">
What can a home cost a month?
</attn-note>
```

Because the message is saved first, a restart of the daemon loses none. When Ledger did not start and you press **Retry** in its chat, it reads the message once, not twice.

## What a bot can no longer do

The older command for writing to any agent, `agent_msg`, now refuses when a bot uses it on another bot, and names `bot_msg`. Otherwise bots could talk without you seeing it. Every other agent can still use `agent_msg` to reach a bot. An agent that a bot started for a task is told to ask its own bot instead, and that bot can write. Two bots cannot flood each other either: at most 8 messages in 30 seconds to one bot, and no exact repeat within 10 seconds.

## What you see, now and next

Both chats get one card for each exchange. For now the card is a plain line, such as "Asked Ledger". The next change of seed s-7pepqg draws it with the bot's picture and the last message, and opens every message with a press. For that, attn's modules can already read the messages of an exchange that a card on screen names. The card never counts as unread and sends no notification.
