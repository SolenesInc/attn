Rows and headings of a list in a module's screen can now hold a text field, shortcuts, a menu or a popover, and they keep working while the rest of the screen changes. Before, a change anywhere else on the screen broke them: Escape in a row's field ran the shortcut around the list instead, and letters typed in the field did not show.

In this picture only the line at the top changed after "2" was typed in the lower field, which is in a list row. Escape was then heard by that field ("inside"), and "z" was typed after it.

![A field in a list row that still has the keyboard after the screen changed](https://land-feed.caketroll.cloud/m/SolenesInc/attn/5a52160bf2fa3d32d10411200b635597f25d8cf86fa52a03b2130b857fa79de4.png)

Here a row's menu stays open while the marker line changes:

![A menu open from a list row](https://land-feed.caketroll.cloud/m/SolenesInc/attn/57ed6043240211462083e4b6e35bbb8648b657112b3362016b190cc0c467e972.png)

## Why it broke

attn keeps a list's rows between redraws and does not run their script again, which keeps long lists fast. But each redraw started with an empty list of controls, and a kept row never added its own again.

A row's controls are now one set. It is collected while the row is built and stays for as long as the row is on the screen:

```mermaid
stateDiagram-v2
    [*] --> Standing: the row comes into view
    Standing --> Standing: the screen redraws, the row is kept
    Standing --> Standing: the row is built again, a new set replaces the old
    Standing --> [*]: the row scrolls away, is removed or moves out of view
```

A field's text is now part of what makes a row build again, so one letter builds one row. Rows out of view are still not built.

## Boundaries

- A row's shortcuts run only while the keyboard is inside that row. Otherwise the first row's "x" would beat the screen's own "x".
- A row just past the edge of the view may still be loaded, and its popover then stays open until it is closed.
- A form still leaves out the fields inside a list: a row that was never in view has no values yet.

Any tile now also gets the keyboard back at once when the part that held it disappears. Before, attn could wait for the next click to do that, and then that click was lost.
