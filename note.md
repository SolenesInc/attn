Stacked tiles no longer have a 320pt floor. Cmd+Shift+D and Cmd+Shift+N always stack, and so does a shelf entry dropped on a tile's top or bottom edge. A divider between stacked tiles now stops at the tile's header, so Home's attn tile can sit at its natural height.

![Home's attn tile at its natural 268pt](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e243c7a1ef01884e5db09e3f6f2f5164ea5a58797153c50dc9eb9505d32be5fc.png)
![Sessions dragged to the floor keeps its header](https://land-feed.caketroll.cloud/m/SolenesInc/attn/04df118d859fb1c016f48a057ec611811b58c4848948f3cb167fd5b0d70f18c6.png)
![Ctrl+Alt+D stacks a fourth shell](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3dbf3ec38909fe852a3ac8fb2a134e5720204424bd8058ac16aefbce9e025bf8.png)

Known gap: in a stack of three or more, the daemon re-shares the column when you release a dragged divider, so the tiles above it move. This is older than the change and is waiting on Victor (ask a-3etx4a).
