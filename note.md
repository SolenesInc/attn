The message you are writing in a chat on the phone now stays when you close the app, and it is the same message as on your computer. Start it on one and finish it on the other.

In this clip, the phone app is killed after a few words. The words are there when the chat opens again. At the end, "and" is typed on the computer and appears on the phone:

![the phone's unsent message](https://land-feed.caketroll.cloud/m/SolenesInc/attn/edf61474e6d5ca1c0992a692d0cc102971ba10c9921133cecac608a2a1be2a0d.mp4)

The phone writes each change to its own storage at once, and sends the whole message to your computer after a pause of 0.4 seconds. So a killed app or a lost connection loses nothing. attn's desktop app already worked this way, and now both use the one stored message:

```mermaid
sequenceDiagram
    participant P as Phone
    participant S as Phone's storage
    participant H as attn on your computer
    participant D as Desktop app
    P->>S: each change, at once
    P->>H: the whole message, after a pause
    H-->>P: saved
    P->>S: remove the copy
    H->>D: the message changed
    D->>H: an edit made on the computer
    H->>P: the message changed
```

**When both changed.** If you wrote on the phone without a connection and also on the computer, the message field shows both versions, the computer's first.

**A message without an answer.** If you close the app before the computer confirms a message, it returns to the message field. The phone does not send it later by itself.

**Formatting.** The phone shows the message as Markdown, so bold words appear as `**bold**`. Pictures pasted on the computer show above the words. After an edit on the phone, the desktop's composer shows the Markdown signs too. What the agent receives is the same.

A phone that connects to an older attn keeps the message on the phone alone.
