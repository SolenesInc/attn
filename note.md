# Save a block document's unsaved text before opening it again

A tile that came back with a save conflict or a failed save opened its block document (`.attndoc`, experimental) on the text it showed. The daemon's copy counted as newer, so the unsaved text was removed without a word.

```mermaid
flowchart TD
    B[Tile comes back] --> U{Unsaved text?}
    U -- no --> O[Open the document]
    U -- yes --> C{File changed on disk?}
    C -- no --> S[Save to the file] --> O
    C -- yes --> K[Keep the text on screen until Reload or Overwrite] --> O
```

Before, every path went straight to "Open the document".
