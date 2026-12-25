# The app's Garden tests run on the new Garden

Nothing changes for people who use attn. attn's app has two Gardens: the first one, and a newer one with beds and lenses that a setting turns on. The plan is to delete the first one. Until now, almost every Garden test of the app drew the first Garden, so deleting it would have deleted the safety net too.

The tests now turn the setting on. They cover the list, the board, the seed's page and seeds opened as tiles, and also the tests in other areas that open the Garden on the way, such as asks, keyboard shortcuts and profile switching.

The new Garden opens on "Now", which hides seeds that need nobody. Most tests want to see every seed, so their shared setup switches to "All". The tests of the lenses themselves still start on "Now".

The new Garden's rows and cards say less than the first one's: not how many checks are confirmed, nor who tends a seed. That stays so, by decision. Search results still say how a seed's checks stand, what blocks it and which pull request harvests it, so the tests of those words now search first.

To check that nothing was missed, the whole suite also ran with the app changed to crash whenever it drew the first Garden's list, board or seed page. Every test passed.
