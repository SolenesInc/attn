With `views_enabled` on, Home's attn, Sessions and Pull requests tiles now draw from the view files attn ships (`internal/views/builtin/*.md`), and the code-drawn tiles are gone. An agent can export, edit and restore them like any view. The view language gained what Home needed to look as it did: colored state dots and ✓ marks, section and repo heads with counts, a picture beside a heading (the attn logo), header glyph controls, and a what's-new row that dismisses for the release.

Idle Home is unchanged: with every agent snoozed it draws one frame a minute, and its draw time is at or below the code-drawn Home in the same build.

Before (views off): ![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/19429f0b40679c2078cf370c462d17190c5fd83baaa74df18c412b97f72f96ed.png)
After: ![attn](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2bbf9e12caae0371422364de3933994cabdec21abb5b74342cda5fb0dfb15ff5.png) ![pull requests](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f9dde7fcf9f6149b65ade122d4e710e12dffaa764ccdedae1238702697f2de2e.png)

Each control pressed in its tile (approve, merge, mute, unsnooze, follow, settings, what's new, dismiss): [controls.mp4](https://land-feed.caketroll.cloud/m/SolenesInc/attn/9848ccd80925f27fecc9ec7e5ebc552f9f8e5142c93cff5fb5e18e8377dcf5f2.mp4)
