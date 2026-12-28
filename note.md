Every chat now lets you go on from any of its messages. Edit something you sent, or pick an earlier message in the chat's tree, and send. The turns you leave stay in the tree as a branch of their own, and the agent knows only the branch you go on in.

Until now this was behind the experimental setting "Branches in a chat", which was off by default. The setting is gone and there is no switch. If you had set it, on or off, attn deletes the stored value when it updates. Chats themselves still need **Chat agents**.

```mermaid
flowchart LR
  one["one"] --> two["two"] --> three["three"]
  one --> again["two, edited"]
  again --> live(["you go on here"])
  three --> stays(["stays, to read or go on in"])
```

Two things change for people who never turned the setting on:

- **Esc Esc** in a chat edits your last message, or opens the tree once the chat has more than one branch.
- attn keeps a snapshot of the checkout's files each time you send a message, so that a branch can bring them back. It took 94 ms at the median, and 207 ms in a large repository.

Codex and agy drop the turns you leave, so there you can read an old branch but not go on in it. The chat says so in the panel over the composer. The guide now has a section about branches, under Sessions → Chats.
