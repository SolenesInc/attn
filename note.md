On Linux compositors that draw no window frame (WSLg, GNOME), Rune's minimize, maximize and close glyphs now take the title bar's icon ink and follow attn's theme. attn never set `Cx::caption_color`, so Rune picked black or white from the system's dark preference; with attn's default dark theme on a system that reads light, the glyphs were black on the dark bar and their round wash vanished.

On the WSLg compositor rig: main before, then this change in the dark and light themes.

![Caption buttons before and after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/043f77598c83b24b2cbeb0670b01cd439e0796fb823d195bf6ab5d03eced4370.png)
