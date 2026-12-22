A module's folder that is moved away and back is watched again, so the next save in it runs.

A watch ends when its folder is moved: macOS says that the folder's root changed, and on Linux the watch is dropped. The home did not notice, and later saves were never taken. A watch that ends now counts as a change of its folder, and the next take, or the next command that names the module, opens a new one.

A save or an undo that waited for its turn while modules were turned off now does nothing.

The tests of module folders now also hold on a Mac. Two of them assumed Linux timing: one read a program's log before the program had written it, and one took a late report of a real save for one of an editor's copy.
