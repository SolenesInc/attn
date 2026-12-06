A scripted tile now hears a changed value and draws it in one frame instead of two. Before, the value reached the tile while the view was built, so the tile drew the old handler state and then woke a second frame just to run `tile.changed` and draw again. Now the tile's turn takes the value before the build. Every changed value still reaches `tile.changed`.

Under software rendering, each frame repaints the whole window. With a 2400x1350 window and a dashboard whose value changes every 5 s, the app's rest cost halves: 0.12 cores and 25 frames a minute before, 0.06 cores and 13 frames a minute after. The runs alternate on one machine.

![Queue depth view on the fixed build after the depth moved to 120](https://land-feed.caketroll.cloud/m/SolenesInc/attn/54e4e4cb6692e6c8bde0335cfec169745f36d4596d42457286c4938c0fb2dee9.png)
