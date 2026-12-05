⌘V now pastes into a terminal that an ask or a Settings shell holds, on macOS.

A terminal opened from an ask's command block holds the keyboard, and so do the fix and sign-in shells in Settings → Machines: they take every key, so Tab, Escape and Ctrl+letters reach the shell. On macOS attn left ⌘V to Rune's fallback paste, which only runs when no handler took the key. The holder took it, so nothing was pasted. Desktop tiles were unaffected because nothing holds keys there.

attn now reads the clipboard itself for the paste key on every platform, as it already did for Ctrl+Shift+V on Linux. There is now one paste path instead of a macOS special case.

The ask-terminal and fix-shell wire tests now press the real paste key against a clipboard. They used to inject a paste event, which skipped the path that broke.

Real ⌘V from macOS (input driver) into an ask's terminal in the macOS VM, same ask, before and after:

Before: [ask-paste-before.mp4](https://land-feed.caketroll.cloud/m/SolenesInc/attn/ca76427e39a91318b8dac2c84bd2e44006efacfc3be1121597a55fcbf3e8d0de.mp4)
After: [ask-paste-after.mp4](https://land-feed.caketroll.cloud/m/SolenesInc/attn/44ce9f6f2d0e6d1aa8e11ae3037993cdd2c4e1c329583bd0ffc96829d92e7705.mp4)

![after](https://land-feed.caketroll.cloud/m/SolenesInc/attn/d1f97c61342c32f00fde9c8922bb384de5026831c380a00178c4efff7dd0328a.png)
