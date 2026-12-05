A scripted tile can now move without rebuilding the window. When its `frame(dt)` returns `false`, attn skips its render and the window's commit. `ui.live` handles (offset, scale, rotate, opacity) and canvases still show their new values at the next paint, through the Rune pin's live values and canvas redraw. Any other return renders as before. The script page teaches the opt-out, and Motion, Board and Game use it.

| Update CPU a frame (attn-tile measure, desktop) | Before | After |
|---|---|---|
| 20 animated Motion tiles | 11.7 ms, 1 commit | 1.3 ms, 0 commits |
| 1 Motion beside 19 idle Boards | 5.5 ms | 0.4 ms |
| 20 Swarm tiles (4,000 canvas circles each) | 21.4 ms | 21.2 ms: script time and canvas paint, not commits |

In the app (non-production instance on Xvfb, perf.json), one animating Motion tile:

| Motion tile | Work p50 | Allocated a frame |
|---|---|---|
| Returns `false` | 1.3–2.0 ms | 85 KB |
| A copy that renders every frame | 4.1 ms | 475 KB |

The two screenshots below are the same tile a few seconds apart: the ring of buttons orbited with no render.

![Motion tile, first capture](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0cbf432592af8aaf1e6d1bbb0ad4418d19aa8ba859913303d497df7f3ebe2907.png)
![Motion tile, a few seconds later](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bb9e4b8f6752a3d9d1311c42ea711c4fa3ed59fc1ed91187cd1a122fba18136b.png)
