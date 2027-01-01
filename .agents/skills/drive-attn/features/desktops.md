# Desktops and tiles

A desktop is an arrangement of tiles, like a macOS Space, and several desktops keep separate work apart. Each tile holds a terminal, a chat, a browser page, a document, a seed, an editor, or a module's screen. A desktop lays its tiles out in one row of columns, and a column of several tiles is a stack. When the row is wider than the window, the screen shows part of the row while the shelf in the title bar names every column. People arrange desktops, agents move tiles and name desktops, and crew members and automations start on a launch desktop.

- **People:**
  - **Desktops:** switch, create, sort, or close desktops with `desktop.select1` to `desktop.select9`, `session.prev` and `session.next`, `desktop.overview`, the sidebar, or the palette commands "Go to …", "New desktop", "Sort desktops", and "Close desktop". Hover over a desktop's sidebar row to rename or close that desktop, or drag the row to reorder desktops.
  - **Overview:** open the overview with `desktop.overview`, `sidebar.overview`, `queue.strip.overview`, the shelf's current entry or a folded count, the palette, or by holding the walk keys past the screen.
  - **Tiles:** split, walk, zoom, focus, pop out, or close tiles using their shortcuts, the tile's header, or the palette. `desktop.send1` moves a tile and follows it, while `desktop.sendStay1` moves the tile and stays on the current desktop. The menu of an agent's sidebar row, or the button on another tile's sidebar row, also moves a tile.
  - **Copy an ID:** press the letters of an agent's or a seed's ID in the main part of the window to copy its short ID: in a tile's header, a garden row, card or page, an agent's card, an ask's header, Manage crew, or the Analytics and Machines settings. In a chat, an ask, a document, a seed's page or a review, press an ID's letters the same way. In a module's tile, a card or a surface outside the sidebar, the ID in a label, a button or read-only Markdown copies too, and a press beside it reaches the script. A link that names the agent or seed in words opens it, and so does the mark before an ID, which a document does not draw. A click with the modifier key held opens the agent or seed instead. Right-click, or the Menu key with the ID focused, offers "Copy ID" and "Open agent" or "Open seed". A seed shown by its slug copies its ID.
  - **Arrange mode:** toggle Arrange mode with `arrange.toggle` or the palette command "Arrange tiles". Its hint line names the keys inside the mode, and the palette also offers each arrange step as a command.
  - **Shelf:** press a shelf entry to go to that column, hover over an off-screen entry to peek and reply, or drag an off-screen entry to swap, stack, or reorder columns or to move its column to a desktop in the sidebar. Drop a tile's header on an off-screen entry to put the tile beside that column. Drag a divider to set widths, or double-click a divider to even them.
  - **Settings → Appearance:** set the narrowest tile width, toggle the overview on held walk keys, and pick the tile look.
  - **Launch desktop:** pick a launch desktop from the "Desktop" select in a crew member's launch options or in the automation form.
- **Agents:** agents move terminals with `attn terminal move` and any kind of tile with `attn tile move`, name desktops with `attn desktop rename`, pass `--desktop` to the other `attn terminal` verbs ([terminals.md](terminals.md)) and to `attn delegate` ([delegation.md](delegation.md)), and pass `--launch-desktop` to `attn crew set`, `attn automation set`, and `attn automation apply`. `attn callout` points at a desktop ([callouts.md](callouts.md)), and `attn skill --reference terminal` teaches moves of terminals.
  - `tile-commands`: `attn tile` lists, calls, moves, and takes pictures of any tile in the profile, including chats. `attn tile` closes any tile except a chat, which `attn agent close` ends instead.
- **Triggers:** starting a crew member or running an automation opens its launch desktop. attn removes certain empty desktops automatically (see Removal, below).

## Differs

- **Restart:** desktops, names, order, tiles, stacks, and widths survive a restart. Tile history belongs to each window and starts empty.
- **Flow:** `session.prev` and `session.next` step through desktops in desktop flow and walk the attention queue in attention queue flow ([queue-flow.md](queue-flow.md)). In both flows, their shortcut labels mention the queue only in parentheses.
- **Profiles:** each profile has its own desktops and current desktop. Referring to a desktop by digit, name, or id reaches only the caller's profile.
- **Outposts:** an outpost's terminal has a tile on a desktop at the home. While the outpost is offline, the tile stays and typing is not sent. Agents on an outpost can use `attn tile` too.
- **Linux:** GNOME on Ubuntu 24.04 intercepts the carry and send keys, so rebind them there or use the palette instead.
- **Settings:** a desktop can use the islands look, which dims the other tiles, brightens the active tile's outline, and has no spotlight or rail ([home.md](home.md)). A module's screen can replace the shelf ([modules.md](modules.md)).
- **Copied IDs (`copy-id`):** the ID in an agent's own header only copies, whatever key is held, and its menu offers only "Copy ID", because the agent is already open. A seed's page still offers "Open seed". The sidebar never copies an ID: there, a press on an ID is a press on the row. A garden card still drags by its ID.
- **IDs in text (`copy-id`):** a link whose words are another thing's ID opens its own destination and copies nothing. Each line of a wrapped ID copies, and only the first has a mark. An ID in an ask's choice copies without picking the choice. In a document that is being edited, a plain press places the caret. Two quick presses at one place select a word.
- **Accessibility:** the overview is a list box that keeps keyboard focus and names the highlighted tile as its active descendant. When held keys open the overview, focus stays in the tile.
- **Removal:** attn removes a desktop after it has been empty and not current for 30 seconds, if it is one of two kinds: an unnamed desktop that starts nobody's sessions, or a launch desktop that attn created for one crew member or automation and that nobody has renamed or picked as a launch desktop. For the second kind, the next run creates the desktop again. Every other desktop stays.
- **New tiles:** a tile the user opens goes beside the active column, or below the active tile when opened with `terminal.splitHorizontal`. Running `attn terminal move` or `attn tile move` to a free digit creates that desktop. A document that an agent opens slides into view when the active tile still fits, and otherwise marks its shelf entry for `session.jumpToWaiting`.
- **Closed tile:** when a tile closes, the tile used last becomes active. A popped-out tile becomes active only when no other tile is left.
- **Send to the shelf:** `shelf.sendToShelf` moves a tile to the far end of the row, past the screen. If the tile would still fit on screen, it keeps its place in the row and is held off screen. A tile in a stack becomes its own column at the end of the row.
- **Overview:** below the row, the overview lists the open asks of the desktop's agents. Pressing an ask goes to the agent's tile, not to the ask itself.
- **Who may arrange:** an agent moves itself, agents below it, and any shell. It moves other tiles off, and names, only desktops that show it or an agent below it. The Chief, and a person's own shell outside attn, may move every tile and name every desktop except Home.
- **Tile width:** a dragged width holds only while the window still has the room it had when the width was set. With less room, the column takes an even share.
- **Tile methods:** a built-in tile exposes the commands of its family, with its own seed, page, or terminal filled in. A module's tile exposes the commands declared in its manifest. `attn_record` runs a method only when that method only reads. `press` works only on a surface or a module's screen, because attn records any press on its own buttons as the user's.

## Traps

- The window opens at 1200 by 800, where one tile fits at the default width, and relaunching returns to that size. Widen the window with `bridge set_window_bounds` before any step that needs two tiles.
- `terminal.close` ends whatever runs in the tile, including an agent's session, though it refuses to close a crew member's or a bot's session. In a tile window, `terminal.close` brings the tile back instead.
- The split keys do nothing while the active tile holds neither a terminal nor a chat.
- A tile's header buttons and a sidebar row's buttons appear only on hover.
- When two desktops have the same tile id, `attn tile` names each tile `<desktop id>/<tile id>`.
- Reusing a desktop's number reuses its id, so an old id can name a new desktop.
- Setting `ATTN_EMPTY_DESKTOP_GRACE` (such as `2s`) when the daemon starts shortens the 30-second wait before empty desktops are removed.

## By hand

- **Tile window:** because `bridge` drives the main window only, pop a terminal out, get its window id from `bridge native_windows`, and use the platform's own input and capture tools (on Linux, `xdotool windowfocus`, `xdotool type`, and `import -window <id>`). Confirm that typed text runs in the shell, `terminal.find` highlights matches in the tile window, `ui.commandPalette` opens in the main window and acts on the popped-out tile, and `tile.popOut` brings the tile back.
- **Row motion:** with four shells in a row and two on screen, walk off the screen and take a `bridge shot` right away. The tile that leaves slides out whole while the next tile slides in, and nothing shrinks except a tile whose shell exited. A browser page, an artifact, and a run with Reduce Motion jump without a slide.
- **Accordion after a restart:** fold a stack into an accordion and restart the daemon. Confirm that the stack is still folded.
- **Held walk keys over a browser page:** because `bridge hold` never reaches a browser page, give the page keyboard focus and post real key events in your own VM (`scripts/macvm up --alone`).
- **macOS File menu:** confirm that "Close Pane" closes the active tile or an empty desktop, that "Pop Out or Bring Back Tile" does what `tile.popOut` does, and that neither shows a key.
- **Drop on New desktop:** because `sidebar.new_desktop` shows only during a drag, `bridge drag` cannot name it. Drag a sidebar row onto New desktop with real pointer events, and confirm that the tile lands on a new desktop.
- **Launch desktop selects:** choose a desktop in both the crew launch options and the automation form, then save. Confirm that `attn crew list` or `attn automation show` names the chosen desktop.
- **`attn tile wait`:** this check needs a module's tile that declares an event ([modules.md](modules.md)).
