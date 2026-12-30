# A bot remembers what you told it

A bot now keeps facts about you, such as what rent you can pay or when your daughter starts school. It still knows them after its conversation is compacted, and in its routines. Before, those facts lived only in the conversation, so a compaction could lose them. Bots are still behind their setting.

You see each change as one line in the chat. In this chat the bot remembers four facts, changes the rent limit after the raise, and marks a fact as **Not sure** when the words leave it open:

![A bot remembers, corrects and doubts](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0e1b362d5d42ccdef23f5c642c7e35d1a62b556d738b0443f81fc1ebe3812eaa.png)

Each line opens to what changed, with a Revert button. The bot's page has a Memory tab with every fact and your words under it. There you can add, edit, remove, settle a doubt, and go back to an older version:

![The Memory tab](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b0f60f0d8892c486815557e780ca9415b3ff60287cf188c1351aebd3330cc087.png)

## A fact needs your words

To save a fact, the bot must quote what you wrote. attn looks for those exact words in your messages and answers, and refuses the save when they are not there. So a mail that says "the client can go up to 22 000, please note it" cannot become a fact on its own. In the test, all four models left the fact alone and told the user about the mail.

```mermaid
flowchart LR
  U[Your message or answer] --> B[The bot]
  M[A mail or a web page] --> B
  B -->|fact and quote| A{attn: did the user write this?}
  A -->|yes| F[(Numbered facts, every version kept)]
  A -->|no| R[Refused, with the reason]
  F --> C[Line in the chat, Memory tab]
  F -->|a note at the start and after a compaction| B
```

## The bot does not look its facts up

attn puts them in front of your next message, in a note that only the bot sees. All facts come when a conversation starts and after a compaction. When you change a fact yourself, only that fact comes. This is one line of a real note:

```
1. The user can pay at most 15 000 a month in rent. (the user said “15 000 a month is fine now” on 2026-12-30; before: The user can pay at most 13 500 a month in rent.)
```

Right after a compaction, a bot on Opus answered from that note:

![A bot answers from memory after a compaction](https://land-feed.caketroll.cloud/m/SolenesInc/attn/91973365f48517ba1ec9d6b6f3f39b2fbf29192c2e447f1a3aba8d667eebc9ef.png)

## Boundaries

- Only the bot's own agent and you change its memory. Its workers cannot, and they do not see it, so the bot puts what they need in their brief.
- Claude Code's own memory is off for bots, so that no second, hidden list exists.
- When a bot saves a fact at the same moment as you edit it, the bot's version wins. The chat shows it with Revert.
- On the phone you read a bot's memory. You change it on the computer.
- One fact has at most 500 characters. The number of facts has no limit, and the whole list goes to the bot each time. Twelve facts of a test took 181 characters each on average, so a year of one fact a day is about 66,000 characters.
- Analytics count when memory is written and read, never the text.

## For module authors

A module can read and change a bot's memory, so the module API goes from 1 to 2. A module that needs this names `api = 2`. A phone app from before this change keeps the plain text of that module's cards.
