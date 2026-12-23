A link to a file in another profile's Notebook no longer opens it, draws it as a picture, or brings it to another machine. This holds at the home and on every outpost.

Notebooks lie outside attn's data folder, and opening a path refused only the data folder. The home's own paths and an outpost's now go through one opener, `openPathHere`, which refuses both. The file tests missed this because their Notebooks lay inside the data folder; they now lie beside it, as real ones do.

A symbolic link in your own Notebook now opens the file it leads to, such as one in a repository. Before, attn refused it.
