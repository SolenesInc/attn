# A module's agent rows open attn's own agent card

A module that lists agents, such as the Sessions module that can stand in for the sidebar, now opens the same card attn's own sidebar opens. Rest the pointer on a row to see the agent and everyone in its delegation chain. Press the mark at the row's end to keep the card open and use its keys. Until now Sessions drew a card of its own that had to imitate attn's, and could not resume a closed agent or open the ledger. That copy is gone.

In the clip, the pointer rests on a row, a press pins the card, the arrows move through the agents, and Escape closes it. The row the card belongs to has a ring, and the row of the agent picked in the card has a tint. (Rows below the example agents are blanked.)

![The card opened from a module's row, pinned, moved through and closed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0d2fa6e2a6a644f884595cde95f4fedf60da73193c1231f1182bee71d7df80bf.gif)

## How it works

A module draws an agent's row with `ui.agentRow`. When the row has the agent's `id` and `chain`, and no `onChain` of its own, attn takes over what the mark and the pointer do:

```mermaid
flowchart LR
  own["attn's sidebar, queue, tile header"] --> card["attn's agent card"]
  row["ui.agentRow in a module"] -- "hover, leave, press" --> card
  card -- "ring and tint" --> row
  card --> acts["open the seed, ask, pull request or ledger; resume"]
```

A module that passes `onChain` still answers the press itself. When the card opens, closes or moves, attn builds again only the rows whose ring or tint changed. An idle minute draws nothing, as before.

## Where the card opens

Beside a sidebar the card opens to the right of its row, and under a title bar it opens below. In a tile, a row is as wide as the tile, so there is no room to its right. There the card opens below the row, or above it when there is more room above. In a short window the card's agent list scrolls.

![The card in a tile as wide as the window](https://land-feed.caketroll.cloud/m/SolenesInc/attn/df497e7b77a57e0640a016aca83c1dfab6b15511e130d7e12b2b7f1a059fb335.png)

## Every agent card, attn's own too

- Agents at the same level are now in order of name. They were in the order they started.
- The card closes when a menu, a dialog-like popover or the asks screen opens over it, and when its row leaves from under a pointer that has not moved.
- Pressing outside a pinned card gives the keyboard back to where it was, as Escape does.

In a module's sidebar or title bar, Escape on a crew pill or a desktop number now leaves the keyboard there. It used to drop it, so the next Tab started again at the title bar.

Modules are still behind `modules_enabled`, which is off by default. A row inside a popover that closes on a press outside shows no card, because such a popover closes cards.
