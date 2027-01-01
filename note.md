CI on main has been red since modules were turned on for everyone. This fixes it.

One failure was a bug in the app. On a first start, the Chief's setup opened over Home, but a tile of Home had the keyboard. Escape and Enter did nothing in the setup. Now the setup has the keyboard, and the tile gets it when the setup closes.

The other failures were tests that expected a new profile to open on an empty desktop. It opens on Home now, which has tiles and cannot be renamed or closed.
