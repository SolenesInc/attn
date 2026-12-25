A module's title bar keeps its buttons when the module adds keyboard shortcuts to them. Before, putting `ui.keys` around the row of buttons stopped the bar from making room: in a crowded bar the wide parts stayed and the last button was squeezed to nothing.

The same module screen in a 1,200 point window, with shortcuts around its row, before:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eda84ba5f44506f18623a5c016bc390bbc98e897ff9a2ae1e553e372c00fa745.png)

And after, where the wide part has shortened and "Last command" is whole:

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b961129914721e6f80f21f37342c56630d4781e42a132d3b79cbe638bd1bcd9f.png)

A crowded title bar measures where a screen's drawing ends, and asks its parts to shorten, one step at a time, while that end lies past the room there is. It finds the end from the parts of the row the screen draws. `ui.keys` draws that row under a name of its own, so the bar could no longer find the row, measured the space it had been cut to instead, and concluded that everything fitted.

```mermaid
flowchart LR
  S["the screen's ui.keys"] --> R["its row of buttons"]
  R --> E["where the last button ends"]
  E --> B["the title bar takes the next step, or none"]
```

`ui.keys` now keeps the row known under its new name, and shortcuts inside other shortcuts are followed to the row within. The steps, their order and the way they come back as the window widens are the same with and without shortcuts. Which shortcut answers a key has not changed: the innermost one that names it.
