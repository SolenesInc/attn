Agents can now write scripted tiles from `attn view guide script` alone: the page covers a tile script's shape, `@attn/tile`, the elements, canvases, frames, limits and how to read errors, with the four reference tiles as checked examples. `attn view read` now says whether a window runs a view's script (`script: x.luau (runs in the app)` or `(not running: …)`) and lists the script's problem with its line until it runs again; the app reports both over the new `view_script_report` message.

Two fresh agents each wrote a working tile from the page. The first found that a tile opened with no calling session never ran, and that problems found while drawing never reached the home, because the app had not given the tile host its waker. Both are fixed here.

![a fresh agent's burndown tile, driven](https://land-feed.caketroll.cloud/m/SolenesInc/attn/6f2536eba9cfde00b5d539ff95903ccec1521133cf9e9800b68725b0f4368e41.mp4)
