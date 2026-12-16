A kept view that follows a folder keeps following it after the folder is removed and made again, as a branch switch does, or swapped by rename, and a symlinked folder is followed on Linux. Before, the view kept its old version while still saying it followed.

`view reload` now also rebuilds the watch, which covers a rename further up the path that no event reports on Linux. The macOS side is type-checked but has not been run on a Mac.
