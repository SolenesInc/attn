# Fill in a surface from the phone

When an agent links a surface in an ask or a chat, the phone now draws it there. A surface is a set of attn's own controls that an agent describes as data, such as steps to go through, a form, a table or a board. You can read it, fill it in and send it, and the agent gets the same answers as from the desktop. Before this, the phone showed only the link, and pressing it did nothing.

Here an agent asks whether a release can go out, and links three checks to go through first. The checks take typed notes, and "Send answers" gives them to the agent:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7bf50aab5299e5ad9c852177bfa4c93ce486fe9cac0c1d6210170741db66893d.mp4)

The surface has its own Send, apart from the ask's. If you answered some checks and did not send them, the ask says so above its Send, and tapping a choice then waits for Send instead of answering the ask at once. From left to right: the line, the checks sent, and the ask sent.

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f00221c069f8b46f0a0f7a9b0d374ba7f6a6d43803934bdc12531f7267d61254.png)

Hold a card to carry it to another column. A plain swipe over the cards still scrolls:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5357b2580d69e5f892b39d78f4895ae31753d212d2ea52fa7fdf581f2ad46dce.mp4)

When the agent's script refuses a drop, the card goes back and the reason shows below the board. Android works the same way. This is iPhone, then Android:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b8bb16c5dcf08d7ae6ba6d3f3c2d62014f04bcada997d1c43c9ff0f19b867714.png)

## How it works

The home sends a surface to a phone only while the phone shows it, and always whole, so a phone that reconnects has nothing to piece together. With nothing changing, an open surface adds no traffic.

```mermaid
sequenceDiagram
  participant A as Agent
  participant H as Home
  participant P as Phone
  P->>H: open this surface (its ask is on the screen)
  H->>P: the whole surface
  A->>H: changes it
  H->>P: the whole surface again
  P->>H: the person's answers
  H->>A: the answers, in its inbox or its script
  H->>P: taken, or refused with a reason
```

The phone draws the controls itself instead of using the desktop's drawing code, because that code has no soft keyboard on a phone. To keep the two alike, one list of controls feeds both, so a new control fails the phone's type check until someone draws it. One file of examples fixes what a form and a set of steps send, and both sides are tested against it.

Closing a surface's tile on the computer no longer closes the surface while an open ask links it. It closes when that ask is answered, dismissed or withdrawn.

## Limits

- Surfaces are still an experiment, behind the setting `surfaces_enabled`. The home needs this version too. With an older home, the phone says that the surface opens on your computer.
- What you filled in stays while the app runs. It is gone when the app is killed, and does not show on the computer.
- A long list or table draws 25 items at a time, with "Show more". On an iPhone 17 Pro Simulator, a table of 1,000 rows took 3.0 s to appear when drawn whole, and takes 0.6 s now.
- A module's screens and its cards in a chat still open on the computer only. The cards come next.
