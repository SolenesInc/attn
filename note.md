# Look for the tile itself in the test of another profile's tiles

`TestEveryTileCommandReadsATileOfAnotherProfileAsNotFound` has failed on main since 0f13590d03. That landing made Modules the one setting for surfaces and the Home desktop too. With Modules on, a profile's first desktop is Home, which holds three module tiles, and the test docks its own tile there and then counted exactly one tile.

The product is right: the test's tile was still there each time. The test now looks for that tile, `tile-theirs`, instead of counting. Nothing but the test changes.
