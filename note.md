A scripted tile now shows a view value that changed while the window was at rest. Before this, a script whose render reads what its `tile.changed` handler kept (the dashboard the script page teaches) stayed on the old value: the tile host queued the change for the tile's next turn while drawing, and nothing woke the window for that turn. A tile that calls `tile.animate(true)` from that handler now also gets its frames; before, the turn had already decided not to run a frame.

Two bench dashboards on a live instance, `depth.txt` 42 → 97 (left: exports `frame`, never animates; right: animates 30 frames per change). Both show 97 within one 2 s interval, and the app used 0 CPU ticks in the 20 s after.

![before the change](https://land-feed.caketroll.cloud/m/SolenesInc/attn/272ffbbec2882bca10a1cbdba3ef629cdb75e6457f5f8beab37c4184ace01fc0.png)
![2.5 s after the change](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1eae269c88db6b764b9c0f52773a6d31bd59f34cd89bb9c6b36c78c67a739a3b.png)
