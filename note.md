# The working line's light costs less than half as much

The light that runs through "Working for …" in a native chat looks nearly the same and uses less CPU. Before, it was a bright copy of the words behind a sliding window. Rune, attn's UI library, painted the whole window again each time the light reached a new letter, and it drew as often as the display refreshes. Now 24 narrow strips in the card's own colour dim the words and fade out in turn, 30 times a second, and Rune moves them without painting again.

The new version in the real app, in dark and then in light:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0928ac4fcc94cf278560aa37dfd1745ea39b7d4c7370f28c9e471fdcca41c465.gif)

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/313b35ea4136e85d9c99a9ea37a35a0da483f3f773a3bdda662694b5b395bfbd.gif)

Pointing at a card with calls changes its colour, so the strips fade away there and the words stay fully bright:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/37810843d2a569095c67c18eae648ea06fa5fc49468428df21ae767f8dee2fd4.gif)

Measured on Linux in a release build with one working chat on screen, leaving out the time to hand frames to the display:

| Light | Frames a second | CPU |
| --- | --- | --- |
| Sliding window | 32 to 37, held back by the virtual screen | 21 ms per second |
| Strips | 28 to 30 | 13 ms per second, or 1.3% of one core |

On a real 60 Hz display the sliding window would draw 60 frames a second and take about 3% of a core, by estimate. The strips keep to 30 on any display, so on a fast one the light may glide a little less. A Mac is not measured.
