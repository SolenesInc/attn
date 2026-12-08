An Edit-mode markdown tile on a file outside the Notebook now follows that file when it changes on disk (bug ba31a5d, found reviewing e72320262).

Before: the tile's folder was never watched, so an agent rewriting the file left the editor on stale text and the user's next save hit a conflict. Now the folder is watched like an editor tile's, and the file reloads while the tile has no unsaved edit. Nothing is lost either way; the save conflict was already visible.

Check: new wire test fails without the change (no `fs_watch`, stale text) and passes with it, on macOS and Linux platform modes; the 98 notebook wire tests and `make check-native` pass.
