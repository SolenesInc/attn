# Go back in a chat from the phone

In a chat on the phone, each of your messages now has a ↩ beside its time. Tap it, and that message and everything after it fold into a card that says how many messages will leave. Your old words are in the field to change. Send, and the agent carries on from that point, as if the later messages had never been there. The × puts everything back as it was, with the draft you had before.

What left is not lost. The card stays in the chat: the eye shows the old messages under it, and ⇄ brings them back and sets aside what came after. Where a harness cannot return them, the card says that they leave for good and has no ⇄.

One round on an Android phone, from choosing a message to bringing the old ones back:

![Going back on the phone](https://land-feed.caketroll.cloud/m/SolenesInc/attn/47a8615eccee93aabc5ea71b4c5ed7b775ef87c44d4536d612015ad51927196c.mp4)

Several go-backs at one place share a card. On the left the phone, on the right the desktop app, whose card also shows the first words and a summary. The phone gets those in a later landing:

![The card on the phone and on the desktop](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d5232e868e57ebdd7ee21a46ef682ca58a53309f69d28bb2206634988d7569e7.png)

A phone often loses its connection just after a tap. The phone sends the same request again under the same name, and the home acts on that name once:

```mermaid
sequenceDiagram
  participant P as Phone
  participant H as Home
  P->>H: go back to message 2, "Teach it quotes" (request A)
  H->>H: sets two messages aside, sends the new words
  H--xP: the answer is lost
  P->>H: the same request A
  H->>P: delivered, still one go-back
```

The ↩ shows only when the home has this change too. An older home would take the new words as an ordinary message at the end of the chat. A phone from before this change skips the card and reads the rest of the chat as before.

Going back is still an experiment, off by default. Turn on `chat_go_back_enabled` on the home to try it.
