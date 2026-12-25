The strip in the middle of the title bar, the shelf, is now a place you can fill. A module can bring a screen for it, and you pick that screen in the command palette. Modules are experimental and off by default, and with them off nothing changes.

The shelf normally names the tiles on the current desktop:

![The title bar with attn's own shelf, naming four tiles](https://land-feed.caketroll.cloud/m/SolenesInc/attn/07c9ac1003246d4b69dbc7f1abdc7911bf637b2c4332ae7afeae0fc583fcc1c6.png)

Here the person picked a module's screen instead. The rest of the bar stays as it was:

![The same title bar with a module's screen that shows the next two events](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dd50b8e3643ff1ace7c426663a6e266bb99deeb3bcef42a81605afaf692ef708.png)

"Show … as the shelf" in the palette picks a screen, and "Show attn's own shelf" takes the pick back, even after its module is gone. Each profile keeps its own pick.

## The Sessions bar has its shelf back

A module can also replace the title bar itself, as the built-in Sessions module does. Until now such a bar left the shelf's room empty. It now shows the shelf, and the shelf works there as in attn's own bar: press a tile's name, drag it to reorder, drop a tile on it, hover to peek.

![The Sessions module's title bar, now with the shelf](https://land-feed.caketroll.cloud/m/SolenesInc/attn/07c9ac1003246d4b69dbc7f1abdc7911bf637b2c4332ae7afeae0fc583fcc1c6.png)

A module's bar doesn't choose what the shelf shows. It only marks where the shelf stands, and attn fills that spot with the person's pick:

```mermaid
flowchart LR
    pick["the person's pick, one per profile"] --> what{"picked a module's screen?"}
    what -->|no| own["attn's own shelf"]
    what -->|yes| screen["the module's screen"]
    own --> spot["the shelf's spot"]
    screen --> spot
    spot --- a["attn's title bar"]
    spot --- b["a module's title bar"]
```

So a bar and a shelf from two different modules work together without knowing about each other. The shelf screen keeps its own keys, data and commands inside the other module's bar.

## When the window gets narrow

The shelf narrows first, then the title bar gives up its parts one at a time in a fixed order. A picked screen takes part in that: it can say which of its own parts to drop at which step. The shelf leaves near the end, just before the waiting pill loses its words.

One limit stays. attn can only tell that a module's bar is too full when that bar is a plain row. If the row is wrapped in something else, the bar's end is cut off and attn does not warn the author. The module guide says how to write it.
