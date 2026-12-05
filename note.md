The desktop app now draws a view's `:::script` part with the tile host (`attn-tile`): the script draws the whole tile from the view's values, gives answers and runs the view's commands, holds the keyboard while its tile does (Escape leaves, ↩ goes back, attn's chords stay attn's), and gets frames only while its body is on screen, so a hidden tile or one folded in an accordion stack runs nothing. A scripted view may begin with a `# Title` that names its tile. Scripted tiles still show only when the experimental setting is on.

`Scripts::draw` now takes the version of what the view gives the script and asks for it only when that moves, so an animating tile no longer converts the view's data every frame.

![scripted-tiles](https://land-feed.caketroll.cloud/m/SolenesInc/attn/34d572aff1f3b64310702e1a9aadd739d16af5dd4e80e8fe3b65991247884888.mp4)

![titles](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5712e3fba9e97f238576e3f960116bd135c952f5379281f8e4bcd487bc9404f1.png)
