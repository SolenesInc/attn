# Copy an ID, or open what a link names, by pressing it in a terminal

Press the letters of an agent's or a seed's ID in a terminal and its short ID is on your clipboard. It works on the short ID, the full session ID, its first eight characters and a seed's slug.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/56bc602a789094d2e4553066be4ccd7ff572beb86e012f859a87655c5130f1ab.mp4)

A program can also put a link behind words. When `Heron finished the checkout fix` links to an agent and a seed, pressing **Heron** shows the agent and pressing **the checkout fix** opens the seed. attn reads two spellings, `attn://seed/…` and `http://attn.localhost/#seed/…`, because some programs only pass on links that start with `http`. Neither one reaches a browser. The same words without a link stay plain text.

There are three more ways in:

- Right-click an ID or such a link for **Copy ID** and **Open agent** or **Open seed**.
- Hold ⌘L (Ctrl+Shift+L on Linux) for a letter on each ID, then press L again. The list changes to **Copy ag-…**, and the letters copy instead of open.
- A screen reader finds **Copy** and **Open** among the terminal's actions.

The same scene on macOS: after a press, the menu, the letters, and the letters after the second L.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7b2f98f2c384aeba0cec146bc1e1b9da9ba350639df7d5aa00d723593cb773fb.png)

## Who gets the press

Many programs in a terminal read the mouse themselves, and half a click would confuse them. attn decides when the button goes down, and keeps the whole press or none of it.

```mermaid
flowchart TD
  P[Button goes down] --> Q{On a known ID or attn link?}
  Q -- no --> G[The program or the terminal, as before]
  Q -- yes, Alt held --> G
  Q -- yes --> K[attn keeps the press and the release]
  K --> M{Released how?}
  M -- in place --> A[Copy or open]
  M -- after a drag --> T[Select the printed text]
  M -- the text moved away --> N[Nothing happens]
```

attn never marks an ID it does not know, and a link to something unknown never borrows a target from its words.

## Cost

Allocations for each new line of output, on a screen full of matching lines, counted on main and on this change:

| On screen | Before | After |
| --- | --- | --- |
| Plain text | 283 | 283 |
| IDs | 459 | 459 |
| Web links | 283 | 473 |
| attn links | 283 | 911 |

A terminal at rest draws nothing in every case. Drawing an unchanged frame costs 7 allocations more with attn links on screen, and the same as before otherwise.
