A module that draws its own screen can now show a picture with `ui.media`. Until now that part showed only its alternative text, even when the picture was there. The same part in a JSON surface, a screen described as data, already worked.

Before: a module draws attn's logo with `ui.image` and again with `ui.media`. Look at the second one, where only words appear.

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9263939d5136eb35dc2cf9d322f2d9e1fb0dfbf731b3c2bfff6ebc0529f508f2.png)

After: both show the logo.

![After](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ed003ae31a015a6cceb5ba6c818c41bdb60046fd2ab8beecb22e552f0ae0dafd.png)

**Why it failed.** Both kinds of screen share the code that draws a media part, but the picture has to be handed to it. JSON surfaces did that. A module's own screen handed over nothing, so the part fell back to its text. Both now ask for the picture through one function.

```mermaid
flowchart LR
  L["Module's own screen: ui.media"] --> F["Ask the screen for the picture"]
  J["JSON surface: media"] --> F
  F --> H["Module's files on the home, in the same profile"]
  F --> D["Shared drawing: picture, Loading…, or alternative text"]
```

The next picture shows each case: a bundled picture, one from the module's files folder, a missing file, a file that is not a picture, and a sound. A sound stays a label and does not play.

![Each case](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ed504da081db00bd0b571eaae570a956712c490eb218ae4975622c114cdf2e47.png)

**Which one to use.** `ui.media` has a caption and a fixed box of 320 by 200 points, and needs the surfaces setting (`surfaces_enabled`) on. `ui.image` has no caption, and the author chooses its size. The module guide now says so. Phones are unchanged: a module's chat card there does not offer `ui.media`.
