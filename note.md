# An agent's questions now show inside its own tile, with Queue v2 on

Queue v2 is a new setting under **Settings → Experimental**, off by default. With it on, you meet each waiting agent once: its questions open inside its tile instead of in a dialog over everything.

![The agent's tile shows its question. The track at the right of the header has the question, a notice and the terminal.](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d71979e711852217ad14d87574a089b10e81bdcf2fb6ce753197053a705fce41.png)

The small track in the tile's header is everything that agent wants from you: its asks, the oldest first, and the agent itself at the end. Press one to see it, or step along with `]` and `[`.

![A notice, which only informs you, has a diamond on the track and a Dismiss button](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f7b387a55b43b89a2dc9843ede42c0949ea5399b639b7ffe37cc8bd31add8e1b.png)

## Where an answer takes you

Before, sending an answer took you to the next ask in the dialog, whoever asked it. Now you finish with one agent before you meet the next.

```mermaid
flowchart TD
  A[You send or dismiss] --> B{Another open ask<br/>on this agent?}
  B -- yes --> C[That ask]
  B -- no --> D{Does the agent wait for you,<br/>or need an approval?}
  D -- yes --> E[Its terminal or chat]
  D -- no --> F[The next place in the queue]
```

Answering never settles an agent. Only the **Settle** button does, and it shows on the agent's own view, not on an ask. If you press it with a question still open, attn shows you that question instead.

![The agent's own view, with its Settle button beside the track](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3767227d280907e12551f885cd697bf6f89d79947275986705ec9809f3a5e310.png)

## How it works

The tile draws the ask with the same parts as the Asks dialog: the reading pane, the answer bar and the side panel. There is one copy of them, so a change to one shows in both places. The dialog is still there for every ask, and for asks whose agent has closed.

While an ask covers a terminal or a chat, no key reaches what is behind it. A command that you run from an ask opens in a shell beside it. That shell has the keyboard until you go to another tile.

## Limits

- A window shows an ask in one tile at a time.
- A bot's questions stay cards in its chat.
- The phone app does not have this yet. It comes next.
- With the setting off, nothing changes.
