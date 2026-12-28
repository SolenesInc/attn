# A bot's chat only goes on from its end

In a bot's chat you can no longer go back to an earlier message. **Edit** under your messages, the tree button in the header, the arrows between versions, **Add a summary** and **Restore** are gone, on the computer and on the phone. Pressing Esc twice in the composer no longer opens the tree or edits your last message. The same holds for the chats in which a bot's routines run. A message that still waits to be sent can be changed as before.

Look at the top right corner and under the second message. Before:

![A bot's chat with the tree button, the line New branch, Edit and the arrows between versions](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d629a843372fcdb12fc21bffd6e2f57450ea3bc039b3eb713ef7058b8c15951c.png)

After, with the pointer at the same spot:

![The same chat without them](https://land-feed.caketroll.cloud/m/SolenesInc/attn/26ced43b029382c5c1f64ec30ef21a9c7dc15479883df96baec807d04bcfcea8.png)

A bot is someone you keep talking to, and going back raised questions with no good answer, such as where a bot's question card is when it stands on a branch that you do not see. Now a card is always in the chat in front of you.

The home decides this. It tells the apps where a chat stands and how many branches it has, and the apps offer going back only when they hear that. For a bot's chat it now says nothing, so phones with an older app lose the buttons too. If a message still asks to go on from an earlier place, the home refuses it and the chat stays as it was.

```mermaid
flowchart LR
  B[Chat of a bot or its routine] --> H[Home]
  W[Chat of any other agent, also a bot's worker] --> H
  H -- "no place, no branches" --> N[Apps show no way back]
  H -- "place and branches" --> Y[Apps show Edit, versions and tree]
```

A bot's chat that already had branches goes on from the end of the one it was in, and the others are not shown. A phone with an older app can still show the words "New branch" above a message in such a chat.
