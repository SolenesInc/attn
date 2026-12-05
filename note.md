Scripted tiles (behind `scripted_tiles_enabled`) now stop running whenever no one can see them. Before, a tile popped out into a minimized window kept running, and so did a tile under a full-window surface (Manage crew, the full garden, the ledger, the fullscreen Notebook, the Asks sheet). `desktop::bodies_on_screen` is now the one rule every window uses. It checks Rune's window visibility, then whether a surface holds the window, then which tiles are drawn and not folded. While a document is focused, the tabs now name a scripted view by its `# Title` (D12). A plain document keeps its file name.

![Focus tabs: Board and Driftlight by title, notes.md by file name](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f47d3be27cac040ff1c3d5914e7eb524e01160ab818950c56b2c5983cac773eb.png)
![The game after 5 s under the ledger: Paused while hidden](https://land-feed.caketroll.cloud/m/SolenesInc/attn/623b0b967dbf886fbd92944a26d65116fb2ad0729beebcd69a8b9679b9da5d66.png)

Under Xvfb there is no window manager, so a live minimize cannot be shown here; `views::scripts` covers it through the tile window's visibility.
