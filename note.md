You can now type in a chat as soon as you are looking at it. Selecting a session, changing the model, or closing Asks, Settings or the palette leaves the keyboard in the message box, so there is no need to click it first.

In this clip nobody clicks the message box. Watch the text cursor: typing continues after selecting a session, after switching the model, after closing Asks, and after moving to the other session.

![Typing in chats without clicking the message box](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9b637450542b85c0bb308681a6c79e43998dbc3a667bcf670610e6c1c935edff.mp4)

## Why it happened

Each menu and panel had to hand the keyboard back when it closed. Those that did not left it with nothing. With vim keys on, the chat then read your letters as commands for moving through messages, so typing seemed dead.

Now one rule covers them all. When a chat holds the keyboard but nothing in it does, its message box takes it.

```mermaid
flowchart TD
  A[A chat is in front, and nothing on screen has the keyboard] --> B{Are you reading?}
  B -- yes --> K[Keys move through the messages]
  B -- no --> C{Is a call waiting for your approval?}
  C -- yes --> L[Keys answer the approval card]
  C -- no --> M[The message box takes the keyboard]
```

## When the message box stays out of the way

You are reading after you press Escape in an idle chat, move through messages with the keys, or click the chat's words. Selecting the chat again, or clicking the message box, ends reading.

- While the agent works, Escape still stops the run. To read then, click the chat's words.
- Answering an approval card with a key keeps the keys ready for the next card. Answering it with the mouse gives the keyboard back to the message box.

Copy also works from the message box now: with nothing selected in your draft, it copies the text you selected in the chat.
