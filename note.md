The waiting pill in the title bar no longer spills over the notice beside it. Before, with a long count and an unread critical notification, the end of the count ran past the pill's edge and touched the notice:

![Before, at 1200 points wide: the count runs past the pill's edge](https://land-feed.caketroll.cloud/m/SolenesInc/attn/09bb1a91b9546ad7e9a06fbf65f0f11c84fce44f4fe9b9cec0e12c8fd8f17755.png)

Now the pill keeps room for its count and its arrow, and the notice gives up the width:

![After, at the same width: the count and the arrow stand inside the pill](https://land-feed.caketroll.cloud/m/SolenesInc/attn/91d4cd44fd1021a7f1480d585b34d1b6a292dc6274fe44b79c2b494a91c0f84a.png)

The pill had a fixed smallest width of 124 points, enough for "4 waiting" but not for "4 waiting · 20 unreachable". Its smallest width now comes from the measured text of the count, and 124 stays the least for a short one.

The cost is that the notice leaves the bar a little sooner as the window narrows. In the bar pictured here it now goes below 1136 points instead of 1060. With a short count every part leaves at the same width as before. The Sessions module's title bar uses the same pill and changes the same way.
