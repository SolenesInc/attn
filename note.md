# Browser tabs stand inside their browser in the sidebar, and fold away

When a browser tile holds more than one tab, the sidebar lists the tabs under the
browser's row. Those rows used to look like tiles of their own: same indent, same
height, no link to the browser. Now they are smaller, set in, and joined to the
browser by a line, and the tab you see is marked. The next tile's row goes back to
the full size.

An arrow stands where the browser's globe icon was. Press it to fold the tabs
away. The row then shows how many there are, and a dot when one page's title
starts with a count, such as `(3) Inbox`. Pressing the row itself still goes to
the browser. A browser with one tab looks as before.

Left to right: before, after, and after with desktop 1's tabs folded.

![Before, after and folded](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5590286903e50edcb265f7b68e059e310969184bd2e3beeeeea64a0a0a3680f3.png)

The app remembers the fold on this machine for each browser tile, the way it
already remembers folded roles. The fold goes along when the tile moves to another
desktop. When the tile closes, the fold is forgotten: the next browser on that
desktop takes the same id, and should start with its tabs in view.

With the keyboard, Tab reaches the arrow and Space presses it, like the sidebar's
other buttons. Folded tabs are not drawn, so Tab passes them by.
