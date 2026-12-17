Browser tiles can now run on Chromium, behind the experimental `browser_chromium_enabled` switch (off by default). `make install` builds carry CEF 158 inside attn.app, and its helpers run in Chromium's sandbox. Chromium starts with the first browser tile's page, so with the switch on and no browser tile nothing extra runs. The Asks page and artifact tiles stay on WebKit.

Trade-offs: the app grows from 202 to 540 MiB, and Developer ID (release) builds carry no engine yet, so their Settings say so. With a page on screen and the window idle, the app and its helpers use about 22 ms of CPU per minute against WebKit's 10, mostly Chromium's own housekeeping on the main thread, and draw no frames.

Recordings from the macOS VM: a sign-in popup returning to its opener, and a page that stops drawing under a callout.

Still owed: one idle perf-gate run (`scenario-perf-gates.mjs --workloads idle1`) with a Chromium tile open. The gate needs macOS permission to script Finder, which is waiting on Erika. Helper roles were checked with the same classifiers on a live app.

![c8-final-d2](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ae6737f63714391ec7aeca5314c63d6e421f95d1b5c5bbfbb9375a112f1d214e.mp4)

![c8-final-f2](https://land-feed.caketroll.cloud/m/SolenesInc/attn/c71e75f45a3aedf60508134a3feea0802f944d3bdcf3a822a3875c5636b82d53.mp4)
