# A stack stays where you drag it, and Equalize stacked tiles

In a stack of three or more tiles, letting go of a divider made the other tiles jump. A ratio set by hand locks its split, and the daemon's rebalance counted a locked split as one tile of its chain instead of the tiles it holds, so the column was shared out again. It now counts the tiles. Letting go keeps every tile where the drag left it.

To share a stack evenly again:
- **Equalize stacked tiles** (Cmd+Option+0, Ctrl+Alt+0 on Linux, or the palette) clears every height dragged in the active tile's stack.
- A **double-click** on a stack divider clears the heights beside it, as it already does for a column divider.

`desktop_set_split_ratio` with `ratio: 0` now clears a hand-set ratio. Only the app sends it. A plain click on a stack divider no longer locks the split at its current height.

Checked live on a Linux instance under Xvfb with four stacked shells: the lowest divider dragged down stops at 49pt (a 41pt header and the 8pt gap) and the top two tiles keep 240pt after letting go. Ctrl+Alt+0, the palette and a real double-click each return all four tiles to 240pt with no split locked.

The dispatch allowed no other agents, so the adversarial review was a self-review against the guide's three scopes, not separate readers.

![Lowest divider dragged down: the others stay put](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a89d667d72d2a8506621f49c86d37ec0240445547bc433bfcdeac6f88a6fad1d.png)
![After Ctrl+Alt+0: four even tiles](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f7f24863520e4556873be8094e51a575b5856d0fe4ce0973f56b7b61c910beda.png)
