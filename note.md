`attn plugin disable` and `enable` now work on an outpost. Each machine keeps its own list of disabled plugins, and a home move carries the list with the plugins folder.

If you ran a build from `main` with plugin bundles and disabled a plugin at the home, outposts that have it installed turn it on again after upgrading. Run `attn plugin disable <name>` on each of them.
