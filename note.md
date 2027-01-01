# Stop one program from the phone, or move it to the background

While an Attnx agent waits on a program it runs, the chat on the phone now shows two buttons under that program. "Move to background" lets the agent keep working while the program runs. "Stop" ends that program alone, and the agent's turn goes on. Until now the phone could only stop the whole turn, which the round button in the message box still does.

Look at the two buttons under "Watch the build":

![A running program with both buttons](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7516a4740961daa817f257062d37cb9ee02eb03345786816c382ffd1dde9b5b2.png)

A program in the background keeps its "Stop", even though its call has already answered the agent. Here the call says "ran 1 command" and the agent has written on:

![A program in the background keeps Stop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6b3397e6273262e14bd605ee9011fbfce657634a2d2d23f8498b82e13e56a1ad.png)

## Who decides which buttons show

The computer does. Each call in a chat carries a list of what a person can do with it now, and the phone draws one button for each entry. The phone does not work it out from whether the call runs, or from which agent it is. An older attn on the computer sends no list, so no button shows.

```mermaid
sequenceDiagram
  participant P as Person
  participant Ph as Phone
  participant H as attn on the computer
  H->>Ph: call, can stop and background
  P->>Ph: Move to background
  Ph->>H: move this call
  Note over Ph: the button is disabled, a second press sends nothing
  H->>Ph: call, can stop
  Note over Ph: only Stop is left
```

The button stays disabled after the press until the computer refuses it or the call no longer offers it, so the row never claims something that has not happened.

## When a press does not work

The program can end, or someone can stop it on the desktop, just before the press arrives. The phone then shows the computer's own sentence:

![The computer refuses a press](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1aadff7a47b4b86f26a17ed95a13d0d8cecbdb39959bb89ddae2ce8258d2d7c3.png)

When no answer comes at all, such as when the connection closes, the phone says what it could not do and keeps the reason under "Details". The button can be pressed again:

![No answer to a press](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f7bfde1130adcd97b1a5ea8537ca1641da087284156db16e552cd255e0aa9d78.png)

## One more thing that changes

While an agent works, the phone folds its calls into one line above the message box. A call that offers a button now stays in the chat, because a folded call would hide the button.

The pictures draw the app's own view tree in a browser, not a phone. Android and iOS gave identical pictures. Checks on real phone screens follow in a later part of this work.
