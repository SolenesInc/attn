A Claude chat on the SDK port now shows what the SDK adds to a turn: a subagent's call carries its own calls (opened with the chat rows keys, never as rows of their own), background tasks, compaction and informational notices appear as notices, and a turn a usage limit stops ends with the limit's name and when it resets. The stream-json mapper names the limit, so the app only draws it.

![Subagent call opened, Linux](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5d6c4714c4f361f498d3a14fd63e54fe31c9491d2400966c60bef2f2299f3200.png)
![Notices and a usage limit, macOS VM](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5284e536a2197bb4e8b8adb7f69fc56adfc79b79670c35d998631dc1355654f2.png)
