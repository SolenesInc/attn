A module's commands and files now reach the person directly, behind the experimental setting `tile_calls_enabled`.

- **Commands:** give a `[command.<name>]` a `title`, and the command is in the palette and can have a key, if a person may run it and it needs no arguments. It runs for the active tile first. Holding the key runs it once. A module's keys are a setting of each profile, so a module command cannot take one of attn's own shortcuts, which every profile shares.
- **Files in:** a file dropped on a module's screen opens as `attn open` opens it, if the screen opens that type. A symbolic link is refused, and a drop never starts the system's app.
- **Files out:** `ui.dragFile` in a Luau screen, or `file` on a surface node, makes a row drag out as a copy of its file.

On X11 a row does not drag out yet. Rune's drag source grabs the pointer on a window that is never shown, so X refuses the grab. Dropping a file in works there, and Wayland and macOS do both.

The palette and a key, on Linux and macOS:

![Palette and key on Wayland](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bc348116c9bb2276a4bdebab86dca616c1c1021bfeb76ea87376ec90b71d1a38.mp4)
![Palette and key on macOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/877566bcf1641cb5a8c59f88aa9d9f3f4395dd4d88a9311d8649e4a07d0727fb.mp4)

Files in and out, on Wayland, macOS and X11:

![Files on Wayland](https://land-feed.caketroll.cloud/m/SolenesInc/attn/af8c5080bfbe97106b25eef382c07d20c7bb54bb62ab2e8704ed5dbceae1cf1d.mp4)
![Files on macOS](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c0302def20f796a76b9cd7dace32c4240fdcc22b72e1a4f63d1d81d8e4c19f9b.mp4)
![Files on X11, where the row does not leave](https://land-feed.caketroll.cloud/m/SolenesInc/attn/80800151ba2717d3c0f4bac571c84977809e2b8a72c272b3678bfea7590bd080.mp4)
![The drop highlight](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c2e0003b84c3d5b1a32189cb5e3ee3b85b2a6d26c9ee3a07b094904facb9ef6f.png)
![The row after it arrived](https://land-feed.caketroll.cloud/m/SolenesInc/attn/554e3b63c9150f42a7dc4570da98bf09c561efad3511b2c5810a5d2aa2cc4255.png)
