# A bot's chat shows one message for a turn

When `bot_chat_shows` is `last`, a bot's chat now shows only the last thing the bot said in a turn. What it said on the way there stays in the turn's "Worked for" row, beside the calls. Before, every text was a message, so "I will read the ledger first" stood in the chat as firmly as "The rent is paid".

In the clip, the bot writes a text, makes three calls and writes a second text. The first text shows while the bot works. When the second one arrives, the first moves into the work row. The second turn has two texts and no call, and still gets a work row with a time.

![A bot's turn under last](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c2a7e334a37dcf94e30f9493a124113a00a3b3318ccda9d6471d12ea23973f70.mp4)

Open the row to read the earlier text. The turn's line in the minimap carries the message, not the earlier text:

![The opened work row and the minimap's line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/54a22c2131f256db06f5ff4d7dc3b3ea1297efd2eaf836acc8cf0a61a08d19bd.png)

## One rule for every reader

Each run remembers the value its agent started with, so changing the setting moves nothing that is already in a chat. One rule reads that value and says which texts are messages. Everything that shows or repeats a bot's words asks it:

```mermaid
flowchart LR
  run["A run in the chat log<br/>texts, calls, cards, its value"] --> rule{"Which texts<br/>are messages?"}
  rule -->|messages| chat["Chat rows"]
  rule -->|the others| work["The turn's work row"]
  rule --> side["Sidebar line"]
  rule --> phone["Phone notification"]
  rule --> excerpt["Excerpt of a routine's run"]
  rule --> report["Turn report"]
```

| Value | Messages of a turn |
| --- | --- |
| `all` | every text, as before |
| `last` | the newest text |
| `sent` | the texts the bot sent. If it sent none and placed no card, its newest text once the turn ended |

A bot cannot send a text yet: the tool for that comes in a later landing. Chats that are not a bot's own keep the rows they had.

A turn that shows nothing, such as one that ended on a card, no longer rings your phone with words from an earlier turn. Compacting the chat is not a turn, so an answer you snoozed still rings when the snooze ends.

With analytics on, the record of a run says which value it ran with, how many texts the bot wrote and how many did not show as messages.

The phone's own chat view still folds rows by itself. It follows this rule in the next landing of the plan.
