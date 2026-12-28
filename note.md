**Cmd+F finds text in a browser tile's page, on Chromium and on WebKit.** Enter or Cmd+G goes to the next match, Shift+Enter or Shift+Cmd+G to the previous one, and Esc gives the keyboard back to the page. There is also a header button and a palette command, "Find in the browser page".

- The page gets Cmd+F first. attn opens its field only when the page leaves the key, so pages with their own find keep it.
- The field lies over the page's corner. The page keeps its size and place.
- Each tab has its own field. A reload searches again, and another page closes it. The search is not stored or logged.

Trade-offs:

- CEF 158 never scrolls to a match ([cef#4372](https://github.com/chromiumembedded/cef/issues/4372)), so attn does it with a script in an isolated world (`browser/cef/find.js`). CEF 159 makes it unnecessary.
- WebKit starts each search at the top of the page, and gives a count without a position past 1,000 matches or from inside another site's frame.

| | Chromium | WebKit |
|---|---|---|
| Long page | ![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5e6769230532ea871c8f86525e9cdfd62db931c364d8aab48ccc5f78c7b4e98f.png) | ![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f35b55cf37cf1e86eab13d0adc7d84ad36a22d79c78328d8dc1764553dd8d419.png) |
| Frames | ![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/350ca1e4744f1ff7482ce594c0e92b52f31aba4947d15bab0abab6f0c8561153.png) | ![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/bd528c1c5c34ad9d7b3f495c00a78d3c9c0ae2127187700f1225e213d9f20812.png) |
| No matches | ![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/8a000a96ee99d6d2e62c478cdff433bdd479aa1d01c6d30e3c48b4e03170684d.png) | ![](https://land-feed.caketroll.cloud/m/SolenesInc/attn/0429bbf5e0e2eab7dbb53640828c66c5e0e1109bd5a93ef16bf10e1d0017f619.png) |
