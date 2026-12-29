# A failed chat can be dismissed, and you decide when it goes on

When a chat's run fails, the card now stands in the middle of the chat and has a **×**. Esc closes it too. The buttons only fix the problem, such as **Replace key** or **Choose another model**. **Retry**, **Send** and **Send anyway** are gone. Nothing runs until you send a message.

The card for a rejected key:

![Rejected key](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6c1026566c4ac8d5a1aead6652ff3489026bb5a50f482e9f017ece36008808ec.png)

Once the key is replaced, the card shrinks to a line that opens to the error. The chat still counts as failed, because your request was not done, so the line keeps its **×**:

![Key replaced](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c3c3be6925b44d71b4c52a3001c808e131864615179d6e790400d56a17bea353.png)

Closing a card clears the red mark in the sidebar and leaves only the line:

![Dismissed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/31f8c62ea2a652ea3563118a5bcbb8b1bb716f6474312300fb8a4f3ca9447415.png)

A known OpenCode Go limit still holds your message in the composer. Close the warning and press Enter to send it. That chat does not warn again until the next limit, unless you restart the app or switch profiles:

![Limit warning](https://land-feed.caketroll.cloud/m/SolenesInc/attn/105175cc591eb81bd3b20e82fcb42a71b0c8914c8508e200e94cb348e1a899b5.png)

## How it works

The daemon alone decides whether a chat counts as failed. Closing a card sends it a new command, and it writes a hidden entry in the chat's log. That is why the card stays closed after a restart.

```mermaid
stateDiagram-v2
    Failed: Card, chat marked failed
    Fixed: Line with ×, chat marked failed
    Closed: Line, no mark
    [*] --> Failed: a run fails
    Failed --> Fixed: key replaced, model changed, limit reset
    Failed --> Closed: × or Esc, or you send a message
    Fixed --> Closed: × or Esc, or you send a message
```

If attn itself lost sight of a run, for example because the disk was full, closing the failure makes attn read that agent again, so the chat shows what the agent really did.

The phone is unchanged. It already shows a failed run as a line, and still offers Continue.
