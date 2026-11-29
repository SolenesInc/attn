# Fold a stack as an accordion

In Arrange mode, A (or "Accordion stack" in the palette) folds the active tile's stack. The tile you used last keeps the stack's height, and every other tile folds to its header's one line, with no dividers. Going to a folded tile opens it and folds the rest. That works with the walk keys, a click on its line, or Cmd+J (Ctrl+Shift+J on Linux) to a waiting agent. A waiting agent's dot glows on its folded line until you go to it. Folded tiles draw no terminal body, so their PTYs keep their size.

The setting is a column trait on the stack's first leaf (`desktop_set_accordion`), next to the dragged width. It follows the stack through moves, closes and restarts. A tile left alone keeps it, so the column folds again once it is a stack. Equalizing turns it off. No bus fact changed.

Trade-off: a column's traits now pass to the next first tile when the first tile closes or leaves. A stack whose first tile closes now keeps its dragged width instead of dropping it.

![Accordion on](https://land-feed.caketroll.cloud/m/SolenesInc/attn/52f70faa17768768862c0c4b343566cf7fc11b7a751220f69dab6268c2813629.png)
![A waiting agent glows while folded](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c34ab55f88216446929b33e7e52e03fa59d3a77abee8341b83ee31c3119c8a80.png)
![Walking up opens the tile above](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d28294d47f588180bb3085b0e7a872c08854cdc3baddc1f943413924bee05fdb.png)
