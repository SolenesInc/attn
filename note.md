A bot in the sidebar now shows when it needs you. When a bot has a question open with you, its row carries the question mark that other agents already have, with a number from two up, and an idle bot takes the waiting colour instead of the grey dot. Until now the row stayed grey, and only the asks button in the title bar said that something was open.

Scout below has two open questions and Penny has one. The dot beside Penny's name at the top of the chat says the same.

![Bot rows with one and two open questions](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1097bc26d4f53a3b885b96d0742a00e8192d3618ad9ad17276693c81858e286b.png)

The whole window:

![The whole window](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f10b7957fc46258a6b82f5d36ac9caafed6d0c8803ba016bd032bbb2dd70582b.png)

Three kinds of question count for a bot: one that it asked in its own chat, one from a routine of its own, and one from a worker that it passed on to you. A worker's question that the bot still holds back does not count, because you cannot see it yet.

```mermaid
flowchart LR
  chat[The bot's chat] --> open[Open questions you can see]
  routine[A routine of the bot] --> open
  worker[A worker, once the bot passed its question on] --> open
  open --> row[Mark and colour on the bot's row]
  open --> header[Dot in its chat's header]
  open --> home[Its place on Home]
```

The palette, links to the bot and Home follow the same state. On Home, such a bot is listed under "Waiting for input".

Modules get the number as `open_asks` on a bot, and can draw the same mark with `asks` on `ui.botRow`. The Sessions module does.

One boundary: if you close a worker while its question is open, the row stops counting that question. The question stays in the asks panel and in the bot's chat, and you can still answer it.
