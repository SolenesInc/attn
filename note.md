A block's shell now starts at the size of the screen that opened it, and stays that size while other screens show it. Before, the line attn types at the first prompt could run at the wrong width and then be clipped. On the desktop, the app spawned the shell at 80×24 and only later sent the pane's real size. On the phone, the home's app took the size when it showed the same ask.

- The desktop app lays out the panel's pane first and asks for the shell at the grid that fits it.
- The daemon makes whoever opened a block's shell its size owner from the spawn on. A phone that opens the shell again keeps that ownership.

![phone: before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e4caab013df589a8da0853d14d879f08fc2ce2929b61e6f559e756023c8c5e6f.png)

Paired runs on the Android emulator, with the desktop app showing the same ask: before, 3 of 10 runs went wrong (2 ran at 55 columns and were clipped at the phone's 51, 1 stayed at 55); after, 20 of 20 ran whole at 51. With the desktop sheet closed, 10 of 10 ran whole after the fix. Linux app: 10 of 10 whole at the pane's 55 columns.
