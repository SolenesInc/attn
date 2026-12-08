# Phone: an ask's pictures open together in a gallery

On the phone, pressing a picture in an ask now opens all of that ask's loaded pictures in the zoom view, on the picture you pressed. This matches the gallery the app gained in 5c9ee3d1c. Buttons do each action, since a phone has no keys:

| Row | Buttons |
|---|---|
| Frame | ‹ Frame · Play/Pause · Frame › · 1x / 0.5x / 0.25x / 0.1x |
| Picture | ‹ Picture · Two together · Picture › |

Two together stacks the pair on one zoom, pan and clock. Pinch zooms and a drag pans. The gallery opens paused on the first frame.

GIFs play from their bytes through a JavaScript reel (`mobile/core/src/gif.ts`), the phone's twin of `reel.rs`. It keeps a canvas every few frames within 48 MiB and decodes at most one frame per animation frame, so nothing runs while paused or closed.

Each GIF in an ask now shows its first frame alone. Android's image library refused the 809-frame recording on ask a-mz3p5t ("GIF too large: 1208 x 720 x 809 frames"), so it stayed blank. It now shows its first frame.

Measured on the Android emulator (software GL):

- Frame step: median 0.6 ms forward, 1.0 ms back.
- Random seek: median 1.0 ms, max 57 ms.
- WebView renderer memory: 118 MB at open, 163 MB peak over the whole clip.
- CPU: 0% paused or closed.

On this emulator, 1x plays at about 0.6 to 0.7x real time, because the compositor gives about 30 animation frames a second and the page never skips a frame. A 60 Hz phone should keep up (inferred).

Known limits: a picture that is still loading or failed when the gallery opens is left out until it opens again. WebP and APNG animate inline and play without controls.

[Emulator run, 75 s](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ff007c167b42aede078d7e879b57394160e5010efe2fda22e1568184efd90bf1.mp4)
