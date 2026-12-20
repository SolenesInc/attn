Module screens in a tile now take the keyboard when their tile does, the way a view's tile does (behind `modules_enabled`, off by default): move to the tile with attn's keys and the screen's keys work at once; Escape gives attn its keys back unless an open popover takes it first, and ↩ goes back in.

Three faults on the way, fixed for views and modules alike: a `ui.field` that lost the keyboard as it left the screen took it back whenever it was drawn again (Glance's reply grabbed the keyboard each time its chat was selected); a module tile that showed before its module arrived kept saying the screen was missing; and the first showing of a desktop after launch asked for the tile's keyboard before the tile drew, so it never arrived.

Idle, 60 s with a module tile holding the keyboard (Linux, Xvfb): 0 frames on main and 0 with this change with only that module installed; with Glance's stand-in Inbox also installed in a background tab, 12 frames on main and 9 with this change.

![Reply module in a tile: attn's keys move in, Down works at once, Escape and Enter](https://land-feed.caketroll.cloud/m/SolenesInc/attn/79adb6fac4891d72e216dbf3e800e99caabc0f24b0f278946de9100506e685c6.mp4)
![Glance's inbox in a tile (stand-in data): reply, Up/Down back to the chats, Escape, Enter](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d1ab33e1cbae0a131cbb9d4a2622014e56d8e0c8e4a2f3af50dad99a8ff49a4c.mp4)
