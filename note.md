A browser tile's frames can no longer replace the page with `window.open` or a form after a press.

0826d0f6f made every new-window request load in the tile, whichever frame asked. The request now loads only when the page's main frame asked or a link was pressed, as before that commit.

Still open (older than that commit, tracked as s-6d3d5r): a frame's scripted `a.click()` after a press counts as a pressed link and loads in the tile.

`mac.rs` builds only on macOS, so the landing gate does not compile it. It passed `cargo clippy -p attn-app -- -D warnings` on macOS 26.5.2.
