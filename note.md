attn's app opens on WSLg's Wayland again. WSLg's compositor, Microsoft's Weston 9 with its pixman renderer, crashed about 2 s after the window opened: winit's window decorations grew their shm pool under buffers Weston held, and Weston read them through the pool's old mapping. Rune now vendors sctk-adwaita with that pool reserved up front (256 MiB of address space; 3.4 MB resident after a resize stress), so attn repeats sctk-adwaita in its `[patch.crates-io]`. Rune's event loop error now names a lost display server instead of `Exit Failure: 1`, and `make install` on Linux warns when libxkbcommon-x11, which the X11 path needs, is missing.

attn on Ubuntu 22.04's Weston 9 (pixman, no GPU device), at start and after resize drags and maximize toggles:

![attn on Weston 9 at start](https://land-feed.caketroll.cloud/m/SolenesInc/attn/4b551f632cab79ef3afc3179c9bda9514a67849c20798236cfdbf8191cced258.png)
![attn on Weston 9 after resizes](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3c49c7a93d79006222b41ce1178083ba1664daa98b2b2ba11bb0af2bdbf5cc5c.png)
