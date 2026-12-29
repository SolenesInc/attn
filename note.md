**The Board: draw diagrams together with your agents (experimental, off by default).**

Turn on Board in Settings → Experimental (it also needs Modules), then run "Show Board in a tile" from the palette. A person draws with the mouse and keys; an agent reads and writes the same items through `attn module data`. Each item is saved on its own, so changes made at the same time to different items are all kept, and undo leaves alone what someone else changed since. On the same item, the last write wins.

The Board is the built-in module `draw`. Switching it off hides it and keeps the drawings. A profile that already has its own module named `draw` keeps running that version while the switch is on, until `attn module restore draw`. It opens in the desktop app; there is no phone view.

A second commit fixes hex colors on any module's canvas. They were drawn too pale: `#336699` came out as `#7caacb`. Modules that use them on a canvas will look darker, as asked for.

An item that cannot be drawn, such as an arrow to something that is gone, is named at the bottom instead of stopping the Board.

![The Board, with items from a person and an agent, after a restart](https://land-feed.caketroll.cloud/m/SolenesInc/attn/263fef9aed0ca6a1307215a33737062116d5a02fdf2eed11c16003797b0f2e03.png)
![The switch in Settings](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e548d69e821cc59dd057a9badfb8d5067a1f40149de6585be139632651e63bb8.png)
![Broken items are named, and an agent's label stays while the person has the field open](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a3c27d1fbb80e3d8a2d139f89f97aa1d9c9dd48320899b7d3168584f35085551.png)
