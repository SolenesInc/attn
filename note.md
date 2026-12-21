A browser tile no longer flashes white before its page draws. On Chromium, a tile opened from a link stayed white until the page painted; it now shows attn's own background until then. On WebKit, a single white frame just before the page is gone too. Pages with no background of their own are still white once loaded.

Tried in the macOS VM with slow local pages, on both engines: agent open, a markdown link, popups, background and restored tabs, and ⇧⌘B.

Before, while the page loads:

![Before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/347e113aea027c6d95967a167053402161856416f184143d5b42f4ebdf2d4116.png)

After:

![After](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3e83d44f4acefce47e2fe3ae9f80d7bf5cc78e7a195949273b765a183ac9fa33.png)

Recordings: [before](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e440d84950c9bd145809605e373b8da09992118ecff748f3d724a2fb0e8abd4d.mp4), [after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2160531a267d1ba5fcc14507110531e5616b8f96b4f78c399d576d513f74ac68.mp4)
