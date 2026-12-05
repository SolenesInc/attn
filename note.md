Moves Rune to the fork commit that fixes the stale window border on WSLg. Maximizing a window with winit's client-side frame left the old window's border outline drawn over the app.

WSLg's compositor makes every Wayland surface a Windows window of its own. It only removes one when the surface is destroyed, so sctk-adwaita's way of hiding a border part (attaching no buffer) left that part on screen. Rune's vendored sctk-adwaita now destroys a hidden part's surface and creates it again when the part comes back, below the parts after it.

Who sees it: v0.17.1 on WSLg, and today any window that keeps winit's frame (`RUNE_LINUX_FRAME=0`). Today's main window on WSLg draws Rune's own frame, which has no border parts.

![Maximized on a WSLg-like compositor. Left: before the fix. Right: after.](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4e72aa706826e6b704d1042b5e2b88030e604412871026d4238a8cbc28febadb.png)
