# The app no longer quits when a covered window loses focus

If you were renaming an agent in a window that another window covered, and that agent closed, attn's desktop app could quit as its window lost focus. It now stays open, and the rename is simply gone when you come back to the window.

A covered window still hears from the daemon but does not draw, to save power. So its last drawn view can hold a text field for something that has ended. When the window lost focus, Rune, the UI framework attn is built on, asked that field whether a character was half composed, as with a Japanese or accented input method. The field had nothing left to answer with, and the app quit.

```mermaid
sequenceDiagram
  participant D as Daemon
  participant A as App state
  participant R as Rune
  D->>A: the agent closed
  A->>A: the rename ends
  Note over R: covered, so the old view stays
  R->>R: the window loses focus
  alt before
    R->>A: is the rename field composing?
    A--xR: the field is gone, the app quits
  else now
    R->>R: draw up the current view first
    R->>A: ask only a field that is still there
  end
```

The fix is in attn's Rune fork, so it covers every text field in the app, not only the rename. A half-composed character still becomes text when the window loses focus. A covered window stays at rest: it used no measurable CPU over 30 seconds after losing focus, on Linux.
