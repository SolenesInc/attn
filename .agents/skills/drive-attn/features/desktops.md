# Desktops and tiles

A desktop is an arrangement of tiles, like a macOS Space. A tile holds a terminal, a chat, a browser page, a document, a seed, an editor or a module's screen. The desktop is one row of columns, and a column of several tiles is a stack. When the row is wider than the window, the screen shows part of it, and the shelf in the title bar names every column. People arrange desktops, agents move their own terminals, and crew members and automations start on a launch desktop.

- **People:**
  - Desktops: `desktop.select1` to `desktop.select9`, `session.prev` and `session.next`, `desktop.overview`, the sidebar, and the palette's "Go to …", "New desktop", "Sort desktops" and "Close desktop". A sidebar row renames, closes and reorders on hover or by a drag.
  - Overview: `desktop.overview`, `sidebar.overview`, `queue.strip.overview`, the shelf's current entry or a folded count, the palette, and the walk keys held past the screen.
  - Tiles: the split, walk, zoom, focus, pop-out and close keys, the tile's header, and the palette. `desktop.send1` moves a tile and follows it, and `desktop.sendStay1` stays.
  - Arrange mode: `arrange.toggle` or the palette's "Arrange tiles". Its hint line names its keys. The palette has each step as a command too.
  - Shelf: press an entry to go to it, hover one off screen to peek and reply, and drag one to swap, stack or reorder. A drag of a divider sets widths, and a double-click evens them.
  - **Settings → Appearance:** the narrowest tile width, the overview on held walk keys, and the tile look.
  - Launch desktop: the "Desktop" select in a crew member's launch options and in the automation form.
- **Agents:** `attn terminal move`, and `--desktop` on the other `attn terminal` verbs ([terminals.md](terminals.md)) and on `attn delegate` ([delegation.md](delegation.md)). `--launch-desktop` on `attn crew set`, `attn automation set` and `attn automation apply`. `attn callout` points at a desktop ([callouts.md](callouts.md)). `attn skill --reference terminal` teaches moves.
  - `tile-commands`: `attn tile` lists, calls and pictures any tile of the profile, chats included, while `tile_calls_enabled` is on. It closes any but a chat, which `attn agent close` ends. While it is off, agents get no tool and no hint that names tiles.
- **Triggers:** a crew start or an automation run opens its launch desktop. attn removes some empty desktops by itself (Removal, below).

## Differs

- **Restart:** desktops, names, order, tiles, stacks and widths survive. Tile history belongs to the window and starts empty.
- **Flow:** `session.prev` and `session.next` step desktops in desktop flow and walk the queue in attention queue flow ([queue-flow.md](queue-flow.md)). Their label names the queue only in brackets, in both flows.
- **Profiles:** each has its own desktops and current desktop. A digit, name or id reaches only the caller's profile.
- **Outposts:** an outpost's terminal has a tile on a home desktop. While the outpost is offline the tile stays and typing is not sent. An agent there can use `attn tile` too.
- **Linux:** GNOME on Ubuntu 24.04 takes the carry and send keys, so rebind them there or use the palette.
- **Settings:** with `surfaces_enabled` and `modules_enabled` on, a desktop can have the islands look, which dims the other tiles, brightens the active one's outline and has no spotlight or rail ([home.md](home.md)). A module's screen can replace the shelf ([modules.md](modules.md)).
- **Accessibility:** the overview is a list box that keeps the focus and names the highlighted tile as its active descendant. When held keys opened it, the focus stays in the tile.
- **Removal:** attn removes a desktop once it has been empty and not current for 30 seconds, if it is one of two kinds. One has no name and starts nobody's sessions. The other is a launch desktop that attn made for one member or automation, until someone renames it or picks it as a launch desktop. The next run makes it again. Every other desktop stays.
- **New tiles:** a tile that the user opens goes beside the active column, or below the active tile with `terminal.splitHorizontal`. `attn terminal move` to a free digit makes that desktop. A document that an agent opens slides into view when the active tile still fits, and otherwise marks its shelf entry for `session.jumpToWaiting`.
- **Closed tile:** the tile used last becomes active. A popped-out one does only when no other is left.
- **Send to the shelf:** `shelf.sendToShelf` moves a tile to the far end of the row, past the screen. A tile that would still fit keeps its place and is held off screen. A tile in a stack becomes a column at the row's end.
- **Overview:** below the row it lists the open asks of the desktop's agents. A press on one goes to the agent's tile, not to the ask.
- **Tile width:** a dragged width holds only while the window has the room that it was set in. With less room the column takes an even share.
- **Tile methods:** a built-in tile has the commands of its family, with its own seed, page or terminal filled in. A module's tile has the commands in its manifest. `attn_record` runs a method that only reads. `press` works only on a surface or a module's screen, because attn records a press on its own buttons as the user's.

## Traps

- The window opens at 1200 by 800, where one tile fits at the default width, and a relaunch goes back to that. Widen it with `bridge set_window_bounds` before a step that needs two tiles.
- `terminal.close` ends what runs in the tile, an agent's session too. It refuses a crew member's or a bot's session. In a tile window it brings the tile back instead.
- The split keys do nothing while the active tile holds no terminal or chat.
- A tile's header buttons and a sidebar row's buttons show only on hover.
- `attn tile` names a tile `<desktop id>/<tile id>` when two desktops have the same tile id.
- A numbered desktop's id comes back when its number is used again, so an old id can name a new desktop.
- `ATTN_EMPTY_DESKTOP_GRACE`, such as `2s` when the daemon starts, shortens the 30 seconds.
- Known fault: after "Sort desktops" or a drag that reorders, a new desktop right after desktop 1 fails with `rankkey: empty interval`. The hidden Home desktop holds the same place as desktop 1. Move desktop 1 to the end of the order to get past it.

## By hand

- **Tile window:** `bridge` drives the main window only. Pop a terminal out, take the window's id from `bridge native_windows`, and use the platform's own input and capture. On Linux those are `xdotool windowfocus`, `xdotool type` and `import -window <id>`. Typed text runs in the shell. `terminal.find` highlights matches in the tile window. `ui.commandPalette` opens in the main window and acts on the popped tile. `tile.popOut` brings the tile back.
- **Row motion:** with four shells and two on screen, walk off the screen and take `bridge shot` at once. The tile that leaves slides out whole and the next one slides in. Nothing shrinks, except a tile whose shell exited. A browser page, an artifact and a run with Reduce Motion jump without a slide.
- **Accordion after a restart:** fold a stack and restart the daemon. The stack is still folded.
- **Held walk keys over a browser page:** `bridge hold` never reaches a page. Give the page the keyboard and post real key events in your own VM (`scripts/macvm up --alone`).
- **macOS File menu:** "Close Pane" closes the active tile or an empty desktop, and "Pop Out or Bring Back Tile" does what `tile.popOut` does. Neither shows a key.
- **Drop on New desktop:** `sidebar.new_desktop` shows only during a drag, so `bridge drag` cannot name it. Drag a sidebar row with real pointer events. The tile lands on a new desktop.
- **Launch desktop selects:** choose a desktop in each form and save. `attn crew list` or `attn automation show` names it.
- **`attn tile wait`:** needs a module's tile that declares an event ([modules.md](modules.md)).
