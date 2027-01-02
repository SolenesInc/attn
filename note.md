# Stop one program in an Attnx chat, or let it go on in the background

An Attnx agent can run a program: a script that makes many tool calls. Until now the desktop app could only stop the agent's whole turn. A running program now has two buttons of its own at the end of its line in the chat.

- **Move to background** (the layers icon) lets the agent keep working while the program runs.
- **Stop** (the square) ends only that program. The agent hears about it and goes on.

Here a program runs in front. Look at the end of its line: both buttons, beside the red Stop under the message box, which still ends the whole turn.

![A running program with both buttons](https://land-feed.caketroll.cloud/m/SolenesInc/attn/24ba8c14afd9b07ddb5e6d38ee92c8f1b1974fa5bda7f035e61f4e16cde7ff53.png)

After Move to background, the program is listed in the card above the message box. Its line in the chat keeps Stop, because the program still runs.

![The moved program, with Stop on its line](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4d59e0cbf57eb4d34b7d044204eedacb22e80ec1d5908cccf9d3563c43d2b51c.png)

A press can come too late. Then the app shows the reason that the home machine gives, and the button can be pressed again.

![A stop that came too late](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6932f2a97b8214853c4780a3d2431c0f69bde387876dc361c7a9348381ebebdf.png)

## How it works

The home machine decides what a person can do with each call and sends that list with the call. The app draws one button for each entry. It does not guess from the call's status, which is why a moved program keeps Stop although its call has already answered.

```mermaid
sequenceDiagram
    participant P as Person
    participant A as Desktop app
    participant H as Home machine
    H->>A: the call, which can be moved or stopped
    P->>A: Move to background
    A->>H: move this call
    Note over A: both buttons wait
    H->>A: the call, which can now only be stopped
    Note over A: Stop can be pressed again
```

While the agent works, the chat folds its calls into one line above the message box. A call with buttons stays in the chat, so the buttons are in reach.

Tab reaches the buttons and Space presses them. A screen reader hears which program each belongs to, such as "Stop: Watch the build".

Other calls have no buttons, and neither do other agents' chats, because the home machine offers the actions only for Attnx programs.
