# A table opens beside the question that links it

When an ask links a file that a module opens, such as a CSV table, the file now opens in the panel beside the question. Before, pressing the link closed the ask and put a tile on the desktop, so you had to find your way back to the answer you were writing.

Here the half-written answer stays on the left while the table fills the panel:

![A CSV table beside a half-written answer](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7418e853b7bb95e5f9e2502ed20fc2e297b6e41412b8417ba58f31809321ccef.png)

The table has the keyboard as soon as it opens. One Escape gives it back to the answer. While a table is still reading its file, the panel holds the keyboard for it, so Escape works the same then. Pressing the link again shows the tab that is already open. The table keeps its place when you change tab, look at another ask, or close and reopen the asks. "Move to desktop" makes a tile of it, which starts fresh.

A module can have a program that reads the file, as the table does. That program has to learn which file a request is about. The home used to look this up in the desktop's saved tiles, but it saves nothing for a tab beside an ask. So the app now sends the file along with the request:

```mermaid
sequenceDiagram
    participant S as Table screen
    participant A as App
    participant H as Home
    participant P as Table's program
    S->>A: read rows 1 to 200
    A->>H: run "rows", with the file when the screen is beside an ask
    Note over H: for a desktop tile, the home looks the file up
    H->>P: rows 1 to 200 of cities.csv
    P-->>S: the rows
```

This works with Surfaces off. It needs the experimental settings for modules and tile calls, which are still off by default. An agent cannot press or read a screen beside an ask, so it cannot reach the answer buttons that way.
