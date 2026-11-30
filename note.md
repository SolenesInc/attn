The Effect UI phone app (`mobile-next/app`) now opens a session from the queue and shows its live terminal: core's ghostty-vt terminal runs in a WebView, with the keys bar, a composer that keeps a draft per session, and Android Back to the queue. The page grants the home's terminal credit after it paints, as `mobile/` does, so a flood stays bounded. Measured on the emulator through the real relay: 1.27 MB/s for a 7.2 MB cat, and 0 frames while idle.

Core's terminal now takes the link's `OpenTerminal` and sends keys through it, so `mobile/` and the island share one input path. That path was re-checked in `mobile/` against a real home.

![Keys bar with the keyboard open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/7965c1bfe65e8eee63be35fbb08ebcdb5b4b674d588f8f22cd2f3d850c664eed.png)
![Scrolled into scrollback](https://land-feed.caketroll.cloud/m/SolenesInc/attn/dba7cd2469a5a6265f15d8a5fa0bada339fd1b707e0544de32968ad8a28da116.png)
![Back in the foreground: output from while away](https://land-feed.caketroll.cloud/m/SolenesInc/attn/915ae628a16bc86b9f6ccc8b78bc14eff31392536e8ce95f5398325312955a35.png)
