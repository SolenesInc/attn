# Modules

Modules let you and your agents change what attn shows without building attn. Each module, declared by `module.toml`, adds screens to attn over attn's own data and the data that the module keeps. A Luau script draws a screen, or a module program fills a surface. A module screen can fill the sidebar, stand in the title bar or on the title bar's shelf, open in a tile, appear as a card in a chat, or draw attn's dialogs. This card also covers surfaces, which are the forms, tables, and steps that an agent draws beside its session for one task.

- **People:**
  - From the palette, people can open a module screen in a tile, put one in the sidebar or on the shelf, and switch back to attn's own sidebar or shelf. The sidebar and shelf choices are the settings `sidebar.screen` and `shelf.screen`. The screen that draws dialogs is chosen the same way (`dialog.screen`).
  - The palette also reloads a folder module (`module-reload-<module>`) or updates a Git module (`module-update-<module>`), sorting to the top when its tile is active and reporting the outcome in a notice. Modules running as built-in or from a plugin, or with no recorded source, offer neither.
  - A module screen for the title bar appears as soon as its module runs, with nothing to choose. Only a screen in the middle of the title bar waits for the conditions under "Title bar" below.
  - A module command with a title is a palette row (`module-command-<module>/<command>`) when it needs no arguments or has `ask`, and the user can give it a shortcut ([shortcuts.md](shortcuts.md)). It runs a program, opens a screen with the command, or saves an item to the module's data.
  - `ask` turns the palette into the command's question, also from its shortcut.
  - A `tile` or `sidebar` screen that no command opens has the row "Open <title>" (`module-tile-<module>/<screen>`).
  - When an agent opens a surface, the surface appears in a tile beside that agent's session. What the user sends from the surface arrives in that session as a message from the user.
  - When an ask links to a surface or to a file that a module screen opens, pressing the link shows that surface or file beside the question in the Asks panel ([asks.md](asks.md)).
  - `draw/open`, `draw/new`, the launcher and the Notebook's files pane open or make a board. The pane and the Board's menu rename and delete it.
- **Agents:**
  - `attn module` manages modules (list, install from Git or a folder, update, reload, fork, open, undo, restore, remove, and data). `attn module guide` covers the workflow, scripts, programs, types, and surfaces.
  - `attn module open` shows a module screen in a tile without moving keyboard focus (with `--subject` when the screen takes one).
  - `attn surface open` shows a surface, and `attn surface read` returns the surface's text and any answers. `attn surface shot` takes a picture of a surface or a module screen, and `attn surface press` presses that surface or screen.
  - `attn tile call` runs a module command from its tile, and `attn tile wait` waits for an event that the module declares ([desktops.md](desktops.md)).
  - `attn chat place` places a module screen as a card in the caller's chat, and works only for a chat's own agent.
- **Triggers:** none for the feature itself. Once a module runs, attn keeps its programs running, runs scheduled programs, and redraws a screen whenever data read by the screen changes.

## The modules that attn ships

| Module | Screens | When it is available |
| --- | --- | --- |
| `sessions` | `sessions` draws a sidebar with agents in the same order as attn's own sidebar. `bar` stands in for the attention queue bar. `home` lists asks, owed turns, agents, and waiting seeds in a tile. | Always on. |
| `about`, `pull-requests` | One tile each, shown on the Home desktop beside `sessions/home` ([home.md](home.md)). | Always on. |
| `dialogs` | `dialog` draws the questions before a desktop closes and before a module approves a pull request, and those of `attn.confirm` and `attn.dialog`. No other dialog does yet. | Always on. |
| `bots` | The bot page in a tile, and the cards in a bot's chat ([bots.md](bots.md)). | With `bots_enabled` and `chat_agents_enabled`. |
| `draw` | `board`, titled "Board", is a canvas on which the user and agents draw together. A board has pages, and its message to an agent names the one on screen. | With `board_enabled`. |
| `video` | `player` plays MP4, MOV, and M4V files in a tile, or beside the ask that links to the file. | On macOS. |

The repository also holds example modules that you can install with `attn module install examples/modules/<name>`. Installing a new module also starts its programs.

## Differs

- **Flow:** only attention queue flow shows a module's sidebar. Desktop flow keeps attn's own sidebar and offers no palette command for a module sidebar, although a sidebar screen still opens in a tile in desktop flow.
- **Title bar:** a title-bar screen sits at the start, at the end, or in the middle of the title bar. A screen in the middle replaces the attention queue bar, but only while the sidebar is hidden and a screen from the same module is chosen for the sidebar.
- **Next and previous agent:** in attention queue flow, while a module screen is chosen for the sidebar, `session.next` and `session.prev` follow the first list on that screen, even when the sidebar is hidden. Both actions skip any agent whose machine cannot be reached.
- **Tile titles:** a tile shows the module's title alone when the screen has the same title as the module, or when the module has only one screen that opens in a tile. Otherwise, the tile reads `<module title>: <screen title>`. A tile opened for a file or a bot takes the name of the file or the bot instead.
- **Notices above a screen:** a tile and the sidebar show a notice when a script has a problem; an unloaded module tile shows a notice when the module fails to load. Only a tile shows a notice when a program has stopped. In that tile, when no field has keyboard focus, pressing `r` starts every program of the module. The title bar, the shelf, chat cards, and dialogs show none of these notices.
- **Recordings:** on macOS, MP4, MOV, and M4V files open in the `video` module by default. On Linux, a linked or dropped recording opens in the system's app, although `attn open` still docks a tile.
- **Screens that open files:** a screen that opens files, such as `video/player`, is not in the palette, and `attn module open` refuses it without `--subject`. Pass `--subject <file>` or open a file instead.
- **Agents' presses:** an agent's press has the same effect as a user's press, except that it sends no message to an agent from a module screen. On a surface, the message that the press sends names the agent instead of the user. In a tile that is scrolled out of view, attn refuses any command that would open or move something in the window, such as `session.goToDashboard` or `agent.open`. Other commands still run.
- **Messages to an agent:** a module screen can send an agent the user's message, with or without a picture of the tile. The message names the module, and only the user's own click or key on a screen that they see sends it. attn refuses to send it from an agent's press, a drag or a timer. Phones send it too.
- **Dialogs:** when the chosen screen is broken or draws nothing, attn draws the dialog itself, and only `attn module show` says why.
- **Approving a pull request:** a module that attn did not ship can approve a pull request only after the user confirms the approval in a dialog.
- **Versions:** `attn module undo` steps back one version at a time (or `--to` any version) and restores its source. `attn module restore` returns a built-in or plugin module to version 0, or a locally forked Git module to its newest Git version offline.
- **Plugin modules:** if a built-in module has the same name as a plugin module, the built-in module wins. When a profile changes a plugin's module, the profile runs its own version and plugin updates leave that version alone until someone runs `attn module restore`. A plugin update that changes a program stops that program until someone starts it.
- **Built-in module programs:** a module program runs only from a version that the profile owns or from a plugin, so `attn module start` refuses a module that runs as attn ships it.
- **Profiles:** each module, its data, its programs, and the chosen sidebar, shelf, and dialog screens belong to one profile. Deleting that profile removes all of them.
- **Restart:** a module's versions and saved data survive a daemon restart. Data that is not declared `saved` is gone after a restart, along with every open surface and its tile.
- **Closing a surface:** closing any tile of a surface closes it unless an open ask links to it. Closing its session always closes it.
- **Outposts:** modules live at the home. An agent on an outpost forks a copy to its own machine, installs that folder (recording `<machine>:<path>`), and reloads later edits from there. For a file or folder on an outpost, a module program handles it from a process running on that outpost unless `where` overrides it ([outposts.md](outposts.md)). A file can be dragged out of a screen only when it is on the desktop app's computer.
- **Phones:** a phone draws only a module's chat cards, not its other screens ([phones.md](phones.md)).

## Traps

- Keys in the accessibility tree start with the screen place: `tile.tile-module-<module>-<screen>:<key>` in a tile, `tile.sidebar:<key>` in the sidebar, `tile.titlebar.<module>:<screen>:<key>` in the title bar, and `tile.dialog:<key>` in the element `dialog`. Because the outermost element of a screen loses its own key, look for text inside the tile instead.
- In a module screen, a text field is the element `<key>.input`. In a surface, a field carries its key on its box instead, so type into the text input that has that key as its name.
- A surface's nodes are `tile-surface-<id>/_surface.<id>/<node>` in a tile and `<ask>-surface-<id>/_surface.<id>/<node>` beside an ask. The nodes of a module's own surface are `tile-module-<module>-<screen>/<module>.<screen>/<node>`.
- When a screen fills the window, `bridge find` still finds elements covered behind that screen, while `bridge tree` leaves them out. Only `bridge tree` proves that a screen fills the window.
- Taking a picture or sending an agent press works on a tile that is scrolled out of view, but never on a tile on another desktop. When the tile is on another desktop, the refusal names that desktop.
- The `board` example ignores keys while a dropped card is still moving, so press a key with `attn surface press` before the drag.
- Installing, updating, or reloading a module checks each script, but each screen starts with empty data during that check. An error caused only by real data appears when a window draws the screen: above a tile, above the sidebar, or as "Stopped drawing" in a chat card. `attn module show` lists that error, along with warnings, such as an unknown color, that no window shows.
- `attn module show` lists a screen's problems only for windows that have shown that screen. A screen marked "not shown (errors unknown)" may still be broken.
- When a module is removed, its tiles remain and report that the profile has no such screen. Close those tiles, or the next check finds them.
- Because `bridge type` sends every key in a single frame, it can stop a screen that redraws on each letter. Use `bridge compose` for long text instead.
- Changing a built-in module leaves versions behind that no command deletes. `attn module restore` runs attn's version again, but those versions remain.

## By hand

- **Files between attn and other apps:** this check needs a real drag. Use Finder in the macOS VM ([macOS VM](../../../../docs/internal/macos-vm.md)) or a file manager in the same compositor on Linux. Drag a `.csv` file onto a tile of the `table` example. The tile reads "Drop to open", and the file opens beside the tile. If you drag a file of a type that the screen does not open, no such message appears. To drag out of attn, install a module that draws a row with `ui.dragFile` (no example does). Drag that row into a folder. The folder holds a copy.
- **A file on an outpost:** this check needs a second machine ([outposts.md](outposts.md)). Install `examples/modules/table` and run `attn open <file.csv>` in a shell on the outpost. The tile shows the file's rows, and `attn module programs` lists the program with that machine. Stop the bridge. A strip under the rows says that the machine is unreachable, and the strip disappears once the machine is connected again.
- **Plugin modules:** install a plugin that declares a module with a program. `attn module ls` names the plugin, and the program does not run until you run `attn module start`. Fork the module, edit and install the copy, and then update the plugin. The profile's own version still runs, and running `attn module restore` switches back to the plugin's version.
- **A video:** on macOS, run `attn open <file.mp4>`. The tile plays the video. On Linux, the tile explains why it cannot play the video and offers "Open in your player".
- **A picture pasted into a screen:** install a module whose field has `onPaste` and whose screen draws and saves the pasted image name (no example does). Copy a picture and paste it into the field. The picture appears at once and stays there after the app restarts.
- **A real agent changes the sidebar:** ask a fresh agent in one sentence to group the agents in the sidebar by bed. The agent reads the guide, forks `sessions`, edits the copy, and installs it. The sidebar redraws with its cursor and scroll position unchanged, and `attn module undo sessions` brings back the previous sidebar.
- **An idle module costs nothing:** show the Sessions sidebar, leave the app alone, and record its frames for 60 seconds. Nothing draws after the first frame, except that the age of an owed turn updates once a minute.
