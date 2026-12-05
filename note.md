Moving a view tile to another desktop of its profile no longer loses what the window keeps for it. Before, an unsent entry, answer drafts, a file still uploading and the Send waiting on it, folds, the highlight and a scripted tile's running script were all dropped. The app now carries this state along the moves the daemon already reports in `moved_leaves`, and never matches tiles by id, so a tile in another profile that shares the id still starts clean.

Live, on an isolated instance under Xvfb: a draft typed into a view's entry on desktop 1, ⌥⌘2 moved the tile, and the draft is still there on desktop 2. Running it from there sent the text to the view's command.

![Before the move, desktop 1](https://land-feed.caketroll.cloud/m/SolenesInc/attn/eb0d3085aa07ce45946a599e5b873a50d09b90fab94153d9f9d2d6796cc68a7f.png)
![After the move, desktop 2](https://land-feed.caketroll.cloud/m/SolenesInc/attn/61ce42195c51fdc3195cda67122fd07d4966fb5951554aa207eba6ecc6346a34.png)
![The moved draft ran from desktop 2](https://land-feed.caketroll.cloud/m/SolenesInc/attn/a2d61142618b93e7a0a6a49359f6d0e7c7f2e357ff8ce85b6cad266aa5a90392.png)
