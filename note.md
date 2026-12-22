On macOS with browser tiles on Chromium (`browser_chromium_enabled`, still off by default), a tab now keeps its `sessionStorage` when its tile's page closes while attn runs, such as two desktops away or after a switch to another profile. Before, sites that keep a sign-in or a draft there lost it.

A closing page does what a quit already did: its tabs' values are read, for at most 0.5 s, into the tile's file in the profile's Chromium folder, and the tile's next page gives them back. The file of a tile that is gone is deleted.

Trade-offs: a page whose script hangs still loses its values, and so does a tile moved to another desktop. A page near the 5 MB storage limit holds the app's main thread for about 85 ms as it closes and 150 ms as it opens again; one with 0.25 MB costs about what an empty one does.

![Desktop 1's tab reads its last value after two desktops away, then after another profile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2a5d2ee5678b26fafce8ecb5c532141caba11258e8ac862cc116387951caf926.mp4)
