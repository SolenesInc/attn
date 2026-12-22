A Stack test that edits a review shown from an outpost now fires the outpost's document poll before it waits for the edit.

Since 2d922b16ab the poll runs on the daemon's step clock, which stands still in a Stack test until the test moves it. The test passed only when the tile's first read happened to come after the edit, and failed 13 of 60 runs under `-race` on main. It now fails 0 of 60. Production is unchanged.
