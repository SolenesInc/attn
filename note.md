# A working chat now moves

While an agent works in a native chat, the ring on its live line turns and a light runs through the words "Working for …". Before, the line stood still and only the seconds changed, so a chat at work looked much like one at rest.

The real app, in dark and then in light:

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7425d87d3c442d68b0ee846edb29aa7817250fda9466be9bfb14fb5c7aa5e145.gif)

![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b076b8596593e47391f6186dadffb7df7d098349ea24461a7ea537d239b92f22.gif)

"Needs your OK" and "Compacting" keep their still look, because the first waits on you and the second had no ring before. With Reduce Motion on, the working line stands still too.

The motion costs CPU only while a working chat is on screen. With Settings open over it, the line stands still and the app used 0.2% of a core. Measured on Linux over about 12 seconds, leaving out the time to hand frames to the display:

| Live line | Frames a second | CPU |
| --- | --- | --- |
| Still, as before | 1 | 2 ms per second |
| Moving | 49 | 30 ms per second, or 3% of one core |

Half of that is Rune, attn's UI library, repainting the window each time the light reaches a new letter. The cost on a Mac or a 120 Hz display is not measured.
