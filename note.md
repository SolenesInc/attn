Clicking from an artifact page (tile or asks-panel tab) into a terminal no longer flashes the tile dark for a frame. A click's focus change committed new nodes mid-frame, and before that tree was drawn Rune answered attn's `read_element` for the page from paint data indexed by the old tree, so the native page jumped to the footer's rect for one frame. Rune (fork df3397690) now holds such element reads until a frame has drawn the tree they were found in. Base flashed in 5 of 5 VM runs; the fix in 0 of 5.

The artifact bar's New version button now uses the plain look, so Send stays the only primary button, and ⌘Enter (the send-annotations key) sends gathered comments from the words box and from the page while comment mode is on. Send shows the key while it works.

![before: frames around the click](https://land-feed.caketroll.cloud/m/SolenesInc/attn/21ee43f1f44df37c961a0eb9057b2c211a0f7b04b84893da0c78b2a1ecabc6c2.png)
![after: same click](https://land-feed.caketroll.cloud/m/SolenesInc/attn/09824288fb700bc8a835d92bef23a82a6e9069e471e58d4833e45c15cf577769.png)
![before click-out, base](https://land-feed.caketroll.cloud/m/SolenesInc/attn/73cc5d139df6815d827b15040b05310fad8d361eea0d9db2026ee15f93d708d6.mp4)
![after click-out, fix](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0b9f7ea1fc6ccb4aae450a46abe9433b91af4391964db8d22731945edf29a677.mp4)
![New version, tile](https://land-feed.caketroll.cloud/m/SolenesInc/attn/3af453dd99056c44ec2f02dce794bb13ff2ea92a01a30c88d3919ccaebceb121.png)
![New version, asks tab](https://land-feed.caketroll.cloud/m/SolenesInc/attn/401ca2352b706ed17cb73dd973094271fd894db4d51e0639b2f83db04b1da26a.png)
![Send with its key](https://land-feed.caketroll.cloud/m/SolenesInc/attn/14df605a862b1e77253cfc33dc16f7bec0103cfbd418f584dbac9cd5042d29e5.png)
