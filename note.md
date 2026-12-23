Cmd+Shift+U from a module tile that has the keyboard no longer quits attn.

Rune ran the tile's focus-lost handler partway through the commit that replaced it, and looked up what the pointer was on with the arriving profile's indexes in the elements of the profile being left. With the pointer low in the window and more on screen in the arriving profile, it panicked. The Rune pin moves to the fix (`ff8465ea0`).

A panic with Chromium running now also ends the app at once, after Chromium shuts down (localStorage survived), so opening attn starts a new one. Before, a windowless process stayed behind and took the open. No automated test covers that exit: the packaged app has no outside way to panic. It was checked in a macOS VM with the real crash.

The switch that crashed, before and after it:

![Module tile with the keyboard](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4095258eae88b94b490f459dc8b4f7ae292eb901901f3d5c4f6fdcc874048b79.png)
![The other profile after the switch](https://land-feed.caketroll.cloud/m/SolenesInc/attn/1363deeb112afa33969b7518cd7db5c9980656790e93146b1b4552f860dc0d30.png)
