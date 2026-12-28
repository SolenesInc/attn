A page in attn's Chromium browser is now drawn exactly where your clicks land. Before, the page could slide up behind attn's own rows, so its top was cut off and a click hit the row above the one you pointed at. Reloading put it right until the next time.

It came from the rows above the page: the tab strip that appears with a second tab or a pin. As such a row comes or goes, the page settles into its new height through fractions of a point. Chromium keeps an inner layer that macOS resizes at each step and rounds up, so the layer grew a few points every time and never shrank back. The extra height pushed the top of the page out of sight, and it added up.

After pinning and unpinning a tab 13 times, the page was drawn 199 points too high:

![before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/83c8d1835670cd4ea247793bc72006f45c256b34642a899154cb460e74b7203a.png)

After the same 13 times, with this change:

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0fad0cb90a8231d3916571c2c0c349301aaa0a2dabca7c8b8982c068b826878f.png)

attn now places the page, and the frame it is clipped to, on whole points at every step, so there is nothing to round. WebKit tiles get the same whole points and never had the drift.
