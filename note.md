A module's screen can now take over the whole window, the way attn's video player does. Until now a module could only draw inside its tile or beside an ask. Modules are still experimental and off by default, so nothing changes for anyone who has not turned them on.

In the clip, a small test module fills the window from its own button. Watch the menu open above the filled window, Escape close the menu, and the next Escape put the screen back in its tile. The render count also stands still while only the pointer moves. When the pointer rests for three seconds, the row of controls hides.

![A module screen fills the window and goes back](https://land-feed.caketroll.cloud/m/SolenesInc/attn/605871cd6071de693a191db5cb578ab3dd20c7d424bb1c4720bcc85ebdd674c3.mp4)

A module's script gets three functions:

- `attn.fillWindow(true)` fills the window, also from a timer or from an agent's press. It does nothing for a screen that the person does not see, or while attn's own palette or a dialog is open. The screen that fills the window takes the keyboard.
- `attn.fillsWindow()` says whether the screen fills the window now.
- `attn.screenIdle(3)` says whether the person has left the screen alone for three seconds, for example to hide a row of controls.

Escape gives the window back before the script hears the key. A script can fill the window again after that, but attn's own keys keep working: the person can open the command palette, close the tile or leave the desktop.

```mermaid
stateDiagram-v2
    state "In its tile, its own window or beside an ask" as Place
    state "Fills the window" as Fills
    state "Fills the window, with a menu open or a field in use" as Inside
    Place --> Fills: fillWindow(true)
    Fills --> Inside: the person opens a menu or a field
    Inside --> Fills: Escape
    Fills --> Place: Escape, a profile switch, or the keyboard goes to another tile
```

It is the same screen drawn in another place, not a second copy, so the script keeps running with everything it knew. While it fills the window, its tile stands empty. attn itself watches the pointer and runs the script again only when the answer of `attn.screenIdle` changes.

This also fixes an older bug. After a switch to another profile and back, a module's tile could keep showing its previous, stopped script, and presses in it did nothing until something else made it draw again.

One limit: a click without any pointer movement does not count as activity for `attn.screenIdle`. attn's own player works the same way.
