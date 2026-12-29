When a bot has a question for you, the question now stands at the top of the bot's chat. Before, only the dot beside the bot's name turned pink, so you could not see what was asked.

The header shows the oldest open question and counts the others. It covers the questions of the bot, of the workers it started and of its routines, because all of them wait for you in the same chat.

![One question in the header of a bot's chat](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e16bd227cca5b1642e59a91b856e3a38abd8b740c3564bc5251574587c7bd5ec.png)

Press it, and the chat scrolls to the card where you answer. The card's border lights up in pink for about two seconds, so you see which one is meant. Once you have answered, the header shows the next question.

![The card after a press, with its border lit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b987239f5a2b8a20d3e838f3fef85df268cab1102832a0b96f7e5a7f02c81b9c.png)

A chat reads its older messages in the background after it opens. If you press before it has read back to the card, attn remembers that and goes there once the card has arrived. If the chat has no card for the question, the Asks panel opens instead.

```mermaid
flowchart LR
  press[Press on the question] --> card{Is its card in the chat?}
  card -- yes --> go[Scroll to it and light its border]
  card -- not read yet --> wait[Wait for the older messages] --> card
  card -- the whole chat has none --> panel[Open the Asks panel]
```

In a narrow tile only the "?" fits. A question of an agent that is not a bot still opens the Asks panel.

The "i" beside the question now also says "Open Iris's details" when the pointer rests on it. Before, only a screen reader heard that.
