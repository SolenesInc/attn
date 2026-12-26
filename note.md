# An agent's picture of a tile shows its video

An agent can take a picture of a tile to see what you see (`attn tile shot`). When the tile held a video, the picture had an empty room where the video stands. Now it shows the video's current frame.

This also holds for a tile out of your view. Here the window shows a document, with the video tile beside it out of sight, and the app has just started:

![The window shows only the document](https://land-feed.caketroll.cloud/m/SolenesInc/attn/51086727930babd7df01738b2edf1efec4cb7b976c4b5e259fc3ca3c6431eaf3.png)

The agent's picture of the video tile at that moment, with the first frame at 0:00. It is dimmer because attn dims every tile that is not the active one:

![The agent's picture of the tile out of view](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ac80c5f360408e8e5d8f87b2ebfe1c54773f3207a7a1b1b3abb1daad7146312e.png)

Two things were missing:

```mermaid
flowchart LR
    A[Agent asks for a picture] --> B{Is the tile in view?}
    B -- no --> C[attn paints the tile too faintly to see, so its video loads]
    B -- yes --> D
    C --> D[Rune draws the tile into a picture of its own]
    D --> E[Now with what its videos draw]
```

- Rune, the toolkit attn draws with, left videos out when it drew one part of the window into a picture. attn's fork of Rune now draws them.
- A video loads as it is painted, and a tile out of view was drawn fully transparent, which is never painted. So its video never loaded, and the agent waited 5 seconds for a picture that said "Loading the video…". attn now paints such a tile for the length of the request at an opacity too low to change a color on the screen. The picture takes about 1.4 seconds.

Taking the picture never plays the video, and the app rests again afterwards. A picture larger than the graphics card's largest texture still leaves videos out.

attn's video player is still experimental and off by default.
