An agent's `view_press` followed at once by `view_shot` now pictures the scripted tile at rest. Before, it could show a selected row's fill half way through its fade: the header already said the new row while the old row was still lit. The window now answers a pointer press, hover or drag once the frame that gives it to the tile has run, and a shot lands running motion before it captures. Trade-off: that settle lands every animation running in the window at that moment, not only the tile's. Shots are rare, agent-driven moments, and Rune offers no settle scoped to one subtree.

Measured on a drive-attn instance with the script below: main left 9 of 10 shots stale, and the fix left 0 of 20 pointer and 0 of 10 key shots stale. A real Claude Code session ran `view_press` then `view_shot` in one `attn_do` and got the pressed row alone lit.

Before (main, delta pressed): ![main](https://land-feed.caketroll.cloud/m/SolenesInc/attn/259c0ed7799867313fcf2cd38be3411247134d931b00a3ba1f77e78d46ff9fdd.png)
After (echo pressed): ![fixed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f0d84a93f45ec792456b4d5fc38c9e1ebe0016316a8304e2f9a839bb166e5efc.png)
