# Queue v2 on the phone: one row for each agent

Queue v2 is an experimental setting, off by default. With it on, your phone's Queue lists each agent once, where it used to list an agent under Asks and again under Your turn. The marks at the right of a row are what waits there: a dot for a question, a diamond for something the agent told you, and a ring for the agent itself.

![The phone's queue with six agents waiting](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d85813c81acaeefc19aa94fa544b4d9a223ba9be9606de2512101176cf7534ec.png)

Tap a row and the agent's oldest question opens. The track at the top has one stop for each question and one for the terminal or chat, and you can tap any of them. Send and Dismiss take you on instead of back to the list.

![A question, with the track in its header](https://land-feed.caketroll.cloud/m/SolenesInc/attn/733a7649d6450e58fcec08c3cfda699c776d3c431e9bc91937e7044485f15151.png)

After the last question you land on the agent, if it stopped and owes you a look. The ✓ at the top right is new. It settles the agent and opens the next one in the queue.

![The agent's chat, with the track and the button that settles](https://land-feed.caketroll.cloud/m/SolenesInc/attn/cd55a0eecc226d90b27de72b8ec667ddaa1cd9097d957ecb2a2ecca0918b536f.png)

```mermaid
flowchart TD
  S[Send or Dismiss] --> M{Another open question on this agent?}
  M -- yes --> Q[That question]
  M -- no --> T{Agent stopped, or waits for an approval?}
  T -- yes --> A[Its terminal or chat]
  T -- no --> N{Anyone else in the queue?}
  A -- ✓ --> N
  N -- yes --> NEXT[The next agent]
  N -- no --> L[The list]
```

Your computer decides who waits and tells the phone: for each agent, when the wait began, which questions are open, and whether settling would end a turn. The phone only orders and shows it. A computer with the setting off, or with an older attn, sends none of this, and the phone then shows that computer's queue as before.

Playing six agents through on a computer and a phone also found two mistakes in the parts already on main, and both are fixed here:

- An answer to a stopped agent's last question still took the agent out of the queue. attn types your answer into the agent, and a run that attn starts this way settles the turn. With Queue v2 on, only you settle it.
- Settling an agent that has an open question shows the question and a short notice. The notice hid Send for six seconds. It now stands beside it:

![The notice beside Send](https://land-feed.caketroll.cloud/m/SolenesInc/attn/020ea922053e985cf1b07cc0f74aaa1e7fee270dd975e92d687fbcf48e33a036.png)
