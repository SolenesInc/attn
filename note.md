**Converting a document no longer loses its tile, and an attn doc's tile shows its heading instead of raw JSON.**

- "Convert to Markdown", "Convert to attn doc" and "Convert in place" left the tile on "file not found": the app asked the daemon to point the tile at the new file, and the daemon refuses that for a markdown tile. The daemon now moves the tiles that show a file when it converts it. The tile keeps its place, focus and agent.
- An `.attndoc` tile was titled `{"v":1,"blocks":[…`. It now takes the document's first heading, or the file name.

![An attn doc's tile titled by its heading](https://land-feed.caketroll.cloud/m/SolenesInc/attn/e8c6cbaf721c1f89e8eee9a591059c52c64126a6213bc166ae693268aa5375ae.png)
![The same tile after Convert to Markdown](https://land-feed.caketroll.cloud/m/SolenesInc/attn/b593ecce576fbc5a5fbfb8dbf5bf5c23458a0aab75c7ad4f783ac477007da96d.png)
