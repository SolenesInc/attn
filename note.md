# A module screen that fills the window no longer lets keys through to what it hides

A module is a folder of scripts that adds screens to attn. Its screen, in a tile or beside an ask, can fill the whole window. Three things went wrong while it did.

**An ask could be sent unseen.** With a screen beside an ask filling the window, Cmd+Enter or Ctrl+Enter still sent the answer below it. Now no key acts on that ask. If you type in a field of several lines in the screen, Cmd+Enter submits that field. Once you press Escape and see the ask again, the same key sends it.

**Arrange opened out of sight.** Arrange moves tiles with the arrow keys. It opened below the screen, which kept the keys. Now Arrange ends the filling, and has its keys and Escape.

**A hidden tile could take over.** A second module tile, covered by the first, could fill the window from a timer or when an agent pressed a key in it. Now it has to wait until the first screen gives the window back, and its earlier call is forgotten.

What ends the filling of a tile's screen follows from where the new thing is drawn:

```mermaid
stateDiagram-v2
    InPlace: Screen in its tile
    Fills: Screen fills the window
    InPlace --> Fills: the script asks, and nothing covers the tile
    Fills --> Fills: a palette or a dialog opens over it
    Fills --> Fills: a covered tile asks for the window
    Fills --> InPlace: Escape, or the script gives it back
    Fills --> InPlace: Arrange, Overview, Home or the asks open
```

A script may still fill the window at any time while its screen is in view, also right after Escape. Module screens stay behind their experimental setting.
