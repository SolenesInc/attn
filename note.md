# A module can show a video

A module's screen can now show a video, with controls of the module's own around it. In this test module, the video and the position line are attn's parts. The play button, the time and the two takes are the module's:

![A module's screen with a video, a play button, a position line and two takes](https://land-feed.caketroll.cloud/m/SolenesInc/attn/afc579428571fd2e28c7ccd83ebc23d0f37e5559b319c09301867b47a3dd8ab5.png)

This is a step towards making attn's video player itself a module. The player people have today works as before. Both stay experimental and off by default, and videos play on macOS.

A screen draws the video with `ui.video` and works it with `attn.video`:

```luau
local clip = attn.video("clip")

ui.video({ key = "clip", file = { path = "/tmp/demo.mp4" } })
ui.button({ label = "Play", onPress = function() clip:play() end })
ui.slider({ key = "position", video = "clip", label = "Position" })
```

```mermaid
flowchart LR
    P[Person] -- presses --> S[The module's script]
    S -- play, seek, speed --> A[attn plays the video]
    P -- drags the slider --> A
    A -- state, and each new second --> S
```

- **A script and an agent can work a video too.** An agent's press does what a person's does, and a script may start a video by itself, such as from a timer. A video in a tile that nobody sees waits, without sound, until the person sees it.
- **attn owns the playback.** The video goes on when the module's script restarts, and when its tile moves or gets a window of its own. It ends once the screen no longer draws it. After attn restarts, the video waits.
- **attn says what went wrong.** A missing file shows why, with **Try again**, in the video's place:

![The same screen when the file is missing](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0a03f2f10ac3a1fa33423e1484a0a03500e2554a16f6009fe94d573b34e2c825.png)

- **It costs little.** While a video is paused, the script draws nothing. While it plays, the script draws at most once a second, and only if it shows the time. Dragging the slider runs no script by itself.

A screen can hold 36 videos. That many kept time while playing at once on a test Mac, and 64 made the window answer late.

"Open in your player" also got a fix. It now opens the system's player even when you chose a module to open videos.
