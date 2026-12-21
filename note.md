Two fixes to when attn counts a module as shown, which decides whether its `when = "shown"` programs run:

- A tile whose screen a new version renamed or removed, or whose module was removed, no longer counts. Before, the program kept running behind a tile that says "No module screen".
- Popping a tile out into its own window and bringing it back keeps it counted. Before, the window that let go of the tile could have the last word, and the program stopped while the tile was on screen. Views' script reports take the same path, so they are fixed too.

The app's windows now share which of them last showed each tile, and only that one says the tile stopped.
