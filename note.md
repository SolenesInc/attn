# Pushes and undos no longer stop halfway on a folder's leftovers

When a pushed or restored version had a file where the module's folder had a subfolder with a .DS_Store or an empty folder in it, the write failed after the new version was recorded. The folder stayed half written, and later saves were overwritten. Push, undo and restore now refuse first and name what to take out of the folder. Behind `modules_enabled`.
