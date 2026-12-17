A followed view no longer goes silently stale when a linked subfolder is repointed (`latest -> runs/2`), when a folder above a referenced file is swapped, or when a data file turns into a link after you started following it.

The watcher now watches each step from the followed folder down to every referenced file, and re-arms after every reload. Still not watched: the middle of a chain of links, and folders renamed inside a link's own target path.
