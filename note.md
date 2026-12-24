The line under a bot's name in the sidebar now shows the state of what it talks about. When a bot writes "Heron is on it", with Heron linked to an agent, the row draws Heron's dot before the name: cyan while the agent works, pink when it waits for you, a ring once it is closed. A linked seed gets the drawing of its state, from planted to harvested. The mark follows the agent or the seed, so it changes without a new message from the bot.

Before, attn kept only the plain words of that line and dropped the links, so you had to open the chat to see whether the work was still going.

From left to right: the chosen look, attn's own sidebar, and the built-in Sessions module as the sidebar. Look at the mark before each name.

![The prototype, attn's sidebar and the Sessions module](https://land-feed.caketroll.cloud/m/SolenesInc/attn/aa8322e3b971a10fcbadb49f96904cee5c1cc05725bb16aab75fa01cbc8d96ae.png)

A real run: on the left the seed "Fix" is planted. On the right, in the Sessions module, it has been harvested, and the bot has said nothing since.

![The same line before and after the seed was harvested](https://land-feed.caketroll.cloud/m/SolenesInc/attn/909ced72556754ad3c98b0ca24e8982abfbf4be22264945df865fc12944fc27d.png)

The home keeps the plain line and, beside it, a short list: at which byte each name starts, whether it is a seed, an agent or a bot, and its id. It does not keep the state. The app looks that up when it draws, so a stored line cannot show an old state.

```mermaid
flowchart LR
  reply["Bot's reply<br/>[Heron](attn://session/…) is on it"] --> home["Home<br/>plain line + where each name starts"]
  home -->|last_line, last_line_mentions| app["App<br/>state of each seed, agent and bot"]
  app --> own["attn's sidebar row"]
  app --> tile["Module host"] --> mod["Sessions module's row<br/>ui.botRow mentions"]
```

A module that draws bots passes `mentions = b.last_line_mentions` with the line and gets the same marks.

Only names that the bot wrote as links get a mark. A name past the "…" gets none. The line of a question or a failed run has none either, because attn keeps the words of those cards without links. A bot that spoke before this change gets its marks at its next reply.
