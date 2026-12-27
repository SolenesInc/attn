# A bot's chat shows only messages

Open a bot's chat and you read a conversation: what you wrote, what the bot sent you, its cards, and any command that waits for your OK. The commands it ran, its thoughts and its notes to itself no longer appear, on the computer or on the phone.

Before, each reply came with the bot's work around it:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bf8b1173754f508e9f21b6c8992e97c66fec18f2b3d2bf485fcff87e147cfcf5.png)

Now the same kind of turn on the computer. The bot ran five commands for the dentist and none shows:

![after, on the computer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a8e09d659c74b4553813f717c9284e066ed6f70495130873c68f579e3fcf3190.png)

On the phone:

![after, on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/667de585dd933a7c98c5536e7298e0bec41e1635cbe52c7dfe380a0fc87aa360.png)

A command that needs your OK still shows, and leaves the chat once you answer:

![a command that waits](https://land-feed.caketroll.cloud/m/SolenesInc/attn/85f36ade38c75fd87027541a773cb3593603d9c2591ceadef5e74a7df74ec0ad.png)

## How it works

A bot talks to you by calling a tool named `say`. attn used to hide only that one call, which meant finding it in the format of each agent (Claude Code, Codex, OpenCode, Pi). Every other call still showed. Now one rule in the daemon hides all work in a bot's own chat, by the kind of row:

```mermaid
flowchart LR
  A[The bot's agent] -->|everything it does| L[(Chat log)]
  L --> R{A bot's own chat?}
  R -->|yes: messages, cards, calls that wait| V[Computer and phone]
  R -->|no: everything| V
  L -->|everything| T[attn session transcript]
```

The rule runs before the daemon cuts the chat into pages, so a long job still gives a full page of messages. The log keeps everything, and `attn session transcript` still prints it.

The setting `bot_chat_shows` is gone, because the chat now has one way to show a bot. Other chats, and the chats of a bot's routines, show their work as before. A phone app from before this change draws a bot's turn with its usual fold until it updates.
