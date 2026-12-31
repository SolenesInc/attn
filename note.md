# Review a plan on the phone

You can now read a plan on an iPhone, an iPad or an Android phone and mark what you want changed. Open a seed, or a Markdown note in the Notebook, and tap **Review**. Tap a paragraph, choose Change, Remove or Question, and add a few words. The mark stands in red under the paragraph.

Nothing goes out while you read. One **Send** gives the agent every mark in a single message, each with its paragraph. Before, each comment on a note went to the agent at once, and a seed's body took no comments on the phone at all.

The agent revises the plan and answers each mark with `attn review reply`. The open review then strikes the old words, shows the new ones in green, and puts each answer under its paragraph, as settled or as "Needs you".

Marks before Send. Look at the red words under each paragraph, and at the bar at the bottom:

![An iPad with three marks on a plan, not sent yet](https://land-feed.caketroll.cloud/m/SolenesInc/attn/28163ac8b8729daf48623d150f17bf305438ad58a9c452da3af25ebdf23b714d.png)

The same plan after the agent answered. Look at the struck and green words, the two settled marks, and the one that says "Needs you":

![The revised plan with its changes and the agent's answers](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5ff529d7bfa0f8f54cd556341fda1f81ea42274cbeae2ed7eb319bfb40d1a8d9.png)

On an iPhone:

![The revised plan on an iPhone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/64cec117a950dcb0e2601ebf3c978fdb0a2075f25dd275cc1447b6a69d36a5fe.png)

```mermaid
sequenceDiagram
    participant U as User
    participant P as Phone
    participant H as Home
    participant A as Agent
    U->>P: marks paragraphs
    Note over P: marks are kept on the phone
    U->>P: Send
    P->>H: all marks, and the plan's text at that moment
    H->>A: one message
    A->>H: revises the plan
    A->>H: attn review reply, for each mark
    H->>P: the review changed
    P->>H: reads the plan again
    Note over P: compares it with the text that was sent
```

The home keeps the marks of the last review of each plan with the plan's text at Send, and the phone works out the changes itself. If the phone loses its connection while sending, it sends the same review again, and the agent still gets it once.

A new review starts when every mark has an answer. It drops the settled marks and keeps those that still need the user.

The marks on a seed go to the agent that tends it, or to the Chief when nobody does. The marks on a note go to the Chief. The computer does not show the marks or the answers yet. A computer with an older attn cannot take a review, and the phone says so. It was tried on iPhone and iPad simulators, not on an Android phone.
