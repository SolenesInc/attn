# Stop a background program from the phone's card above the message box

The card above the message box on the phone lists what an agent runs in the background. Each Attnx program in it now has its own "Stop". Until now a person had to scroll back to where the program started in the chat to find that button, and on a long chat the phone may not even have loaded that part.

With one program, the button is on the card itself. Look at "Watch the build":

![One background program with its Stop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8bd987c828ddfeafe4e759e7166ce6f8e94e077887b6ff390e872d3e5cac70f2.png)

With more than one, tap the card to open the list. Each program has its own button, and a press ends that program alone:

![Two background programs, each with a Stop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/274cb6ebbbe75382ecdcfff9dc2a7ce32ed4ef230a38f241b2f09a48060c04c8.png)

## What the computer now tells the phone

The chat already said, for each call, what a person can do with it. The list of background work is sent apart from the calls, and named only the task and when it began. Each task in that list now says what a person can do with it too, by the same rule as its call, so the two places cannot disagree.

```mermaid
flowchart LR
  P[A running program] --> R[One rule: what can a person do with it now]
  R --> C[Its call in the chat]
  R --> T[Its entry in the background list, new]
  C --> B1[Buttons under the call]
  T --> B2[Stop on the card]
```

A press on either button sends the same request with the id of the call. If the program has just ended, the phone shows the computer's own sentence, as it does for the button in the chat.

## Where it does not show

Only Attnx says what can be done with its background work for now, so the background commands of other agents, such as Claude Code, get no button. An older attn on the computer does not send the new part, and the card then looks as it did before. An older phone app ignores it. This is version 70 of what the computer and the phone agree on.

The pictures draw the app's own view tree in a browser, not a phone. Android and iOS gave identical pictures.
