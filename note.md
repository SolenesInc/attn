A module's screen can now draw the small controls that attn's own video player draws: a row of key hints, a spinner, and the player's larger icon buttons, which can also be switched off. Nobody sees a change yet. Module screens show only while the experimental setting `modules_enabled` is on, and the module that will use these, a video player, is still to come.

Each picture block below shows attn's player on top, then the same controls drawn by a module's script, then the script's version with its buttons switched off. In the narrow ones, "full screen" does not fit, so the whole hint is left out instead of being cut.

![attn's player above the same controls from a module, dark and light, wide and narrow](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ac8c29685516d46d64c5cafe0900d615b56d4bea71fd74f23ec158d22cd7b11d.png)

A script writes its keys once and uses the list twice: to hear the keys, and to show what they do. One entry can now name several keys that belong together.

```lua
local KEYS = { { "Space", "play" }, { { "Left", "Right" }, "5 s" }, { "f", "full screen" } }

ui.keys({ key = "player", keys = KEYS, onKey = press }, {
	ui.button({ key = "play", icon = "play", label = "Play", size = "large", disabled = loading, onPress = toggle }),
	ui.spinner({ key = "waiting" }),
	ui.keyHints({ key = "hints", keys = KEYS }),
})
```

`onKey` still hears the one key that was pressed, `Left` or `Right`. An entry with no words binds its key and shows no hint.

Before, an icon button ignored `disabled` without a word and still took the press. It now dims and takes none.

The parts are the player's own code, not copies, so a later change to how attn draws a key hint reaches modules too. To take the pictures, a local, uncommitted patch let the player draw on Linux, with no video loaded.
