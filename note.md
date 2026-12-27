When you go back in a chat on the phone, the agent can now keep a summary of what leaves. This is behind the experimental setting for going back in a chat, which stays off by default.

Going back takes a message and everything after it out of the chat, and the agent forgets those turns. That loses what it learned in them too. "Keep a summary" on the card asks the agent to write down what matters before the turns leave. You can edit the text or remove it, and it goes to the agent with your next message.

In the clip: a message is chosen, its two turns fold into a card, the agent writes the summary, and the message is sent. The summary stays in the chat under its own go-back. A stand-in for Claude answers here, so its replies only echo the question.

![Going back with a summary](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bff42965ca2c9a6868bd3dc6a62301a12a621b364b3f04280769908999d8bc82.mp4)

The button before you press it, the summary ready to edit, and the row that is left behind:

![Three states of the card](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d9cdffe40e19a2eb9ac2c43900f987eb36ae4b6b41e97dd1dc9ab78525bcd119.png)

The row also shows how the replaced message began, so you can tell two go-backs apart. Turns that you open to read now stay inside their card, as on the desktop.

```mermaid
sequenceDiagram
  participant P as Phone
  participant H as Home
  participant A as The chat's agent
  P->>H: write a summary of the turns from this message on
  H->>A: a question beside the conversation
  A-->>H: the summary
  H-->>P: the summary, to edit or remove
  P->>H: the new message, where to go back to, and the summary
  H->>A: the shorter conversation, the summary and the message
```

Send waits while the summary is being written. If writing fails, for example because the connection dropped, the card says why and you can ask again or send without one. The button is off while the agent works, and it is absent where the chat's agent cannot write a summary or the home runs an older attn.

The fade over folded text no longer lets a thin line of the last words show through. Long messages use the same fade.
