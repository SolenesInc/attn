`attn module show` now lists a script's warnings under each screen: a prop or colour the screen ignored, and text the script passes to `warn`. Before, an agent that wrote `p = 16` where Rune's name is `pad` got a screen without its padding and no word about it. No notice shows above the screen, because it still draws.

```
screens:
  feed: feed.luau in the tile; a window shows it
    warnings:
      unknown colour nosuch
      unknown prop `p` (ignored)
```
