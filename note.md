When an agent or a bot names a seed, an agent or a bot, attn on the computer now draws a small mark before the words that shows how that thing is doing: a seed's own drawing for a seed, a filled dot in the state's colour for a live agent or a bot, and a hollow ring for a closed agent. The words stay in the text's own colour with a quiet underline. Before, an `attn://` address in a message was an ordinary blue link, and an id showed no state.

A bot's chat, with each state. The last paragraph links a seed that the garden no longer has, so its words are plain text and take no press:

![A bot's chat with marks](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ba44a747fc5da904f738dbc65281236b517ea4abad8203c8aa01ffa651d4e62e.png)

![The same chat in the light theme](https://land-feed.caketroll.cloud/m/SolenesInc/attn/613dc92485975565f52bbf5d180655715e9f02a12cea572a56c0cf5d3376c147.png)

An ordinary agent's reply, which names a seed by its slug and by its id written as code, and an agent by its id:

![An agent's reply](https://land-feed.caketroll.cloud/m/SolenesInc/attn/93ad869739466719866da19bcbc4327553f8755324b65f43348e43aeb1943075.png)

The same marks show in a review, a seed's page, a crew letter and an ask. A press on a seed or an agent does what it did, and a press on a bot opens its chat. In the Notebook's editor and in a module's text a mention stays an ordinary link. Links in a module's text used to take no press at all, and now they open.

```mermaid
flowchart LR
  text[A text is drawn] -->|asks about each address and id| states[States the drawn texts named]
  states -->|unknown closed agent or old seed: one question| home[Home]
  home -->|answer| states
  push[A seed, agent or bot changes] --> check{Did a drawn text name it?}
  check -->|yes| again[Texts draw again]
  check -->|no| nothing[No text draws]
  states --> check
```

attn runs all day, so a state change must not redraw every chat. The app keeps what the drawn texts named and compares only that:

| One state change | Allocations that 58 more paragraphs of mentions add |
| --- | --- |
| a seed or agent the chat does not name | 45 |
| a seed or agent the chat names | 10,432 |

Over a minute with nothing happening, a chat full of marks paints no frame.

One limit: in a chat, an id written as code has its mark but no underline until the pointer is on it, because Rune draws a link in code without one.
