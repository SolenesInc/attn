Fixes bug bff34e7. The phone's tile view now runs a tile only while some of it shows. It stops when the tile is scrolled out of a clipping ancestor, sits under a transparent ancestor (a covered `Stack` screen), the app is in the background, or the view leaves the window. When the tile comes back, it hears `shown` with the time it was away. On iOS, a tile scrolled out of its scroll view but still inside the window kept running (43 cs CPU per 10 s in the simulator, now 0). On Android, a covered tile kept running (212 ticks per 10 s, now 12). Also on Android, a SurfaceView ignores React Native's clipping, so a scrolled-out tile's last frame showed through other tiles. The view now crops its surface to the part that shows and hides the surface when none of it does.

The proof screen gains an animating pulse tile in a small scroll view, plus a Cover button. Both drives' `tile` step now scroll it out and cover it, and check that it stops and that it hears `shown` when it comes back.

iOS before (wholly clipped by its scroll view, still in the window, still running):
![iOS before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8323c64d8348fa4fc4d8f9ed5c74f008cfd7101445b2bcacbd20bf39ea80d610.png)

Android before: the scrolled-out tile's stale frame shows through the Board tile. After: nothing of it shows; partly scrolled out, it is cropped at the edge:
![Android before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6eaf7d96cd433ded1dd755c439fb505357ccc28acab74fdb5a07bdc9f1f36944.png)
![Android after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a4f0cbb1c28ea52b6b9738f29d024f10afeb93064e85c66d60db94f25e346fe7.png)
![Android partly out](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e128657878796f3aeec74affcd9e9da9637168243e185a618dded9363d564ee6.png)
