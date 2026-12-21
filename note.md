Cmd+T in a browser tile now opens an empty tab with the address field ready. Anywhere else it still opens a terminal. The two are separate shortcuts, `browser.newTab` and `session.newTerminal`, so each can be rebound.

The tile's header also has a **+** button, there with one tab too. It sits in the header because that costs one button's width; an always-visible tab strip would cost a full row.

![An empty tab on Chromium, with an address typed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/2109523e2d47de1d4ace1f7bb220893253f4534690cbc0d724c2e358997ce1c8.png)
![An empty tab in a popped-out tile on WebKit](https://land-feed.caketroll.cloud/m/SolenesInc/attn/f081751eb10168bd58e50e742ee0b57bc5401969503f97b02cee98c3ebf6dc58.png)

- **Agents** keep working on the web tab behind the empty one, `open` included, until you enter an address in the new tab.
- **A restart drops the empty tab.** It is never stored, so it has no sidebar row. If the tile has no web tab left, it comes back with no address.
