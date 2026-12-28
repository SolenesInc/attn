The desktop chat now shows its branches as a tree, and you can go on from any message you sent. This stays behind the setting **Branches in a chat** (`chat_go_back_enabled`), which is off by default. It also needs a home that keeps chats in sessions, which a later step turns on.

Before, going back put the later turns away in a card, and "Bring back" swapped them in again. Now no branch is put away. Choosing a message in the tree only looks at it: the agent and the files stay as they are. Sending from there is what moves the chat.

The clip shows a real Claude Code chat: a message edited into a new version, the old branch looked at and gone on in, files restored, a summary, and the way back to the latest place.

![A chat with branches in use](https://land-feed.caketroll.cloud/m/SolenesInc/attn/88d9530dfe4dd6c0ef8fee4f62cd848f0fd380ea69e64fe1725d172aaffd2b7c.mp4)

## What a place offers

```mermaid
stateDiagram-v2
    Latest: Latest place
    Looking: Looking at an earlier message
    Editing: New version of a message
    Latest --> Looking: choose it in the tree
    Latest --> Editing: Edit, or Escape twice
    Looking --> Latest: Escape, or Go back to the latest place
    Editing --> Latest: Escape
    Looking --> Latest: send, which goes on in that branch
    Editing --> Latest: send, which begins a branch
```

Away from the latest place, a panel over the text field says what sending will do. The tree is beside the chat, or over it when the tile is under 720 points wide.

![Looking at an old branch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7ee3a7bc16b6d7dda33a0b8dd6cd745457ea3a47117eb688656c33c5f98db7e6.png)

Files stay as they are unless you press Restore. "View changes" shows every changed file first, with its diff.

![The files that would go back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/19e25b0872751b93368ebfdcc43d8c4a379c810a9fe685d48dc695cc5ff975f2.png)

## Limits

- Codex and agy cut their own conversation, so a branch you left there can only be read. The panel says why, on the right below. Claude Code, OpenCode, Pi and Attnx can go on in any branch.
- While the agent works you can look at every branch, but the text field only offers Stop.
- A send that is refused keeps the words, the place, the choice about files and the summary.

![The tree in a narrow tile, and a branch that can only be read](https://land-feed.caketroll.cloud/m/SolenesInc/attn/463dc747ce1f8c6d5260979a53f8893ad91440c07fcd5bbf0c80dac0250d9f54.png)
