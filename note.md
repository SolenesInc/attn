Writing in a chat now behaves like writing in an editor:

- The caret and the selection of a draft move on screen with a click or the arrow keys.
- `1. ` on a line begun with Shift+Return keeps its number when the message is sent.
- A chat just launched takes typing at once, with vim keys on too.
- A command the chat has is highlighted at the start of the draft.

![A draft with a highlighted command and a numbered list](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b1fcb4d75747d451244db776d7df44ca2e31fa723ec8be439b82aa8c3afe807e.png)

Sending no longer pins the new message to the top of the tile over blank space. After a long answer that looked like the conversation vanished, until the first tool call scrolled it back. The chat now goes to its end and stays there. The trade-off: a long answer scrolls its own beginning away as it streams.

![The conversation still in view during the next turn's first tool call](https://land-feed.caketroll.cloud/m/SolenesInc/attn/73872289c22cc30022161e6909090cb555a2580f7ebd1e2c29c2d25501ae2ece.png)
