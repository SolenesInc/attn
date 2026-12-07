# Ask gallery: step, pair, pause and slow an ask's pictures

A press on any picture in an ask now opens all of that ask's pictures over the window. Before, it opened only the picture that was pressed. The gallery opens paused on the first frame.

| Key | Does |
|---|---|
| ← → | step between pictures |
| v, ↑ ↓, f | show two side by side with one zoom, pan and clock; pick the other; flip |
| Space, `,` `.` | play or pause; step a frame |
| [ ] | 1x, 0.5x, 0.25x, 0.1x |
| + − 0 1, Ctrl+scroll, pinch, drag, Shift+arrows | zoom and pan |
| Esc | fit, then close |

The ask sheet now decodes only the first frame of an animation. This removed the 520 MiB transient: opening the sheet on the real three-picture ask peaked at 353 MiB, against 813 before. GIFs play through a frame-at-a-time decoder. It keeps a canvas every few frames, within 48 MiB. Measured on Linux:

- Stepping back took 0.49 ms median.
- Paused or closed, the app used 0.1% CPU.

Frames reach the screen without rebuilding the view, so a paused, closed or hidden gallery wakes nothing.

Trade-offs:
- Seeking forward past the furthest decoded frame decodes every frame on the way: 127 ms for an 809-frame clip.
- WebP and APNG show only their first frame. Only GIFs play.

Linux (Xvfb), 42 s run: [c3-linux-gallery-run.mp4](https://land-feed.caketroll.cloud/m/SolenesInc/attn/53bb15b067de70ab8fae67de8637ff2549a0cd2a7d8b96a908ecbf0a1b7b88da.mp4)

![Two together on Linux](https://land-feed.caketroll.cloud/m/SolenesInc/attn/efdf0453032c919622cb8b53c92849f00208e5be8d433103e348e7999bab7262.png)

The run below is from the macOS VM. It was recorded before the fix that moved the first caption clear of the traffic lights: [c3-mac-vm-gallery.mp4](https://land-feed.caketroll.cloud/m/SolenesInc/attn/fdd6a5c281f4720dc32822aead5ed9a5197720f3aff1fa2ba31e07a11fe1d45c.mp4)

![Mac, captions clear of the traffic lights](https://land-feed.caketroll.cloud/m/SolenesInc/attn/69a92c150efe3310dd2851b760c712efab6981c323c6931ce8560aca9d80a93e.png)
