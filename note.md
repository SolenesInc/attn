attn now quits when macOS asks it to while a Chromium browser tile runs: at log out, restart and shutdown, and for **Quit & Reopen** in Privacy & Security.

Before, attn stopped half-way through that quit and stayed open. A browser tab closed after that could not load again until attn was forced to quit.

The fix is one commit in attn's Rune copy, [`patch-suspend-quit-event`](https://github.com/SolenesInc/rune/tree/patch-suspend-quit-event), and this moves the pin to it. Rune used to tell macOS "answer later" and then wait above Chromium's loop, which could never finish. It now holds macOS's request, lets Chromium save and shut down, and ends, so macOS sees attn close and carries on.

In a macOS VM with Chromium running, attn ended 222 ms after a click on the real Quit & Reopen button and came back, and 188 ms after a real log out's request. Page storage written just before a quit is kept. Cmd+Q, Quit from the menu and a plain quit work as before.
