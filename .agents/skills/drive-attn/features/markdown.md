# Markdown tiles

A markdown tile shows a file as a formatted page beside your agents, with headings, tables, pictures, diagrams, and text you can edit in place. Agents open their plans and reports for you this way, and the page updates while the agent keeps writing. A markdown file can also be a review document: the agent tells the story of its change, shows the code in place, and gets your notes and verdict back. This card also covers what attn opens for any other file, such as a picture, a PDF, or a source file.

- **People:**
  - `file.open` and "Open a markdown file" in the palette open the finder. The finder lists recent files, searches by a few letters, and browses any path that starts with `/`, `~`, or a dot.
  - Clicking a link to a file opens that file, whether the link is in a document, an ask, a chat, a seed, a note, or a terminal ([terminals.md](terminals.md)). People can also run `attn open` in any shell.
  - In a document, `terminal.find` finds words, `terminal.toggleMaximize` shows the document alone, and `terminal.close` closes the tile. You can edit the text in place as in [notebook.md](notebook.md), and select text to add annotations as in [annotations.md](annotations.md).
  - Every known agent or seed id in a document appears as a link. Pointing at the link shows a card for that agent or seed, and clicking the link opens the agent or the seed. `terminal.labelIds` opens the same card without a pointer, as in a terminal ([terminals.md](terminals.md)).
  - People can use a review document's keyboard shortcuts without turning on any setting. Its key line lists the shortcuts available at the cursor, and `?` lists all of them. `markdown.sendAnnotations` sends your review with a verdict, and `attn guide code-review` is the user's guide to reviews.
  - "Open in editor" in the palette runs the user's own editor in the folder of the agent on screen.
  - **Settings → Files and locations** holds the settings for the editor, whether a file that an agent sends opens on its own, and what opens each kind of file. "Turn on vim keys for documents" is in the palette, and **Settings → Appearance** has the switch "Read documents with vim keys".
- **Agents:** agents open a file or a seed with `attn open`, begin and check a review document with `attn review`, answer a question from a review with `attn review answer`, and set up language servers with `attn nav`. Each command is also a tool. `attn skill --reference markdown`, `--reference review`, and `--reference code-navigation` each print their rules.
- **Triggers:**
  - When an agent sends a markdown file with its harness's own tool for sending files, attn opens the file beside that agent.
  - Showing a review document, or running `attn review start`, starts the language servers for the languages that the review document shows.

## What opens a file

- **The order (`file-links`):** attn opens a file with the first of these that fits it: the file opener that the user chose or a module screen (`file-openers`), the markdown reader, the picture gallery, the editor tile for text, or the system's app for documents and videos. For any other file, attn shows the file in its folder and displays a notice saying so.
- **File openers by type (`file-openers`):** per-type file openers require `modules_enabled`. **Settings → Files and locations → Opening files** has a row for each kind of file and names what a link opens it in, with buttons where the kind has a second choice. The system's app is a choice only for `.pdf`, `.rst`, `.text`, and `.txt` files, pictures, and recordings. A press on a row saves the choice for every type in it. A type whose opener or choice differs from the rest of its kind has its own row: one that a module opens ([modules.md](modules.md)), one with another choice saved by `attn settings set file_openers`, or one whose chosen opener is gone, which the row says.
- **`attn open`:** it follows only a chosen or declared tile. Any other file up to 1 MiB, a picture or a PDF included, opens as a markdown document, also when the user chose the system's app for its type.
- **Files the editor tile skips:** attn sends a text file to the system's app instead of an editor tile if the file is over 2 MiB or is not UTF-8. attn does the same with a file on the home whose name starts with a dot or that is in a module's source folder. If a script, HTML, or XML file matches one of those cases, attn shows it in its folder instead, because opening it could run it.
- **What attn never opens:** attn never hands a symbolic link to another program. Inside its own data folder, attn opens only the Notebook, module source files, files that it keeps for the profile, and, as documents, files in the homes of the profile's crew members or in the checkouts of its automations. No profile can open a path inside another profile's Notebook.
- **Copies (`file-copies`):** the home keeps a copy of each file linked from an ask or from an agent's chat message. Clicking the link opens that copy only when the original file is gone or its machine cannot be reached. A copy can be read but not edited, and its tile says "Read-only copy". attn does not copy symbolic links, files over 256 MiB, or files in the Notebook. Seven days after a copy's last use, attn removes it, except that copies for an open ask stay.
- **From an ask:** when you follow a link inside an ask, any file that would open in a tile opens instead in a tab of the ask's own panel ([asks.md](asks.md)).

## Differs

- **Recent files:** the recent files list belongs to one profile. Each use moves a file higher in the list, with use in the last half hour carrying the most weight, and opening a file counts for more than an agent's edit of it.
- **Typed search:** when you type a search in the finder, attn searches the folder of the agent on screen, or the Notebook if no agent is on screen, and lists only markdown files and attn docs.
- **Where a tile goes:** when you run `attn open` from a plain shell without `--session`, attn puts the tile on the current desktop of the profile that was used last. If the app is showing Home, `attn open` does not bring that desktop into view.
- **Vim keys (`vim-reading`):** when `vim_mode_enabled` is on, people can use letter keys to scroll, search, and start editing a document or seed that is not being edited, and to move through lists. A review document accepts those same keys even when `vim_mode_enabled` is off.
- **A review's base:** without `--base`, a new review document is a tour of unchanged code. Running `attn review start` again without `--base` keeps the existing base, or moves the base to the head of the last review that the user sent.
- **Answers from a language server:** a language-server answer moves the reader at once, except in two cases: a box is open, or the answer took over a second and a half and the cursor moved while waiting. In either case, the answer waits for 20 seconds in a line above the key line.
- **Language servers:** attn looks for a language server's program in attn's code navigation folder first, and then on `PATH`. A server definition saved with `attn nav set` belongs to the repository's `origin`, so a repository without an `origin` cannot save a server definition. Each server stops five minutes after the last review document that needs it closes (`code_navigation_idle_stop_seconds`).
- **The editor:** to choose the user's editor, attn checks the `editor_executable` setting first, then `EDITOR`, and then `VISUAL` in the app's environment. Turning on `editor_in_terminal_enabled` runs the editor in a new terminal, where `EDITOR` and `VISUAL` come from that terminal's environment.
- **Restart:** tiles, recent files, and unsent notes come back after any restart. Each tile reads its file again, so it shows what is on disk now.
- **Outposts:** a tile reads and saves its file on the machine that holds the file, and review documents search, save edits, and run their language servers on that machine too. The finder shows each file's machine and can filter by machine. A file for the picture gallery, a tile, or an editor tile opens in place, while a file for the system's app is brought to this machine first. A review document for files on an outpost has no button for the editor tile, and "Open in editor" refuses an outpost's folder.
- **Video (`video-player`):** on macOS with `modules_enabled` on, a link to an MP4, MOV, or M4V file plays in the built-in Video module, and `attn open` shows the first frame and waits for the user to press play. With the setting off, or on Linux, a link opens the file in the system's app. On Linux with the setting on, `attn open` docks a tile that cannot play.
- **Size:** a document over 1 MiB shows an error in its tile, and loads again once the file is smaller.
- **Accessibility:** a review document sets the line at its cursor as the active descendant of `tile.<tile>.document`. In the file view, the line at the cursor has the state `selected`.

## Traps

- In a window of the default width, an opened document goes to a tab above the desktop, so its elements are not on screen. Widen the window first.
- For a review document that has problems, `attn open` still prints `opened`, lists the problems as warnings, and exits 0. Only `attn review check` exits 1.
- `attn open` treats a bare name starting with `s-` as a seed id. Write `./s-notes.md` to open a file instead.
- Opening a file again returns to its existing tile only if the path is written the same way. On macOS, `/tmp` and `/private/tmp` open two separate tiles.
- Two clicks on the same link in quick succession count as a double click and open nothing.
- `bridge press` finds a link by the address written in the document, and finds an id link by `attn-session:<id>` or `attn-seed:<id>`. If a sheet and a tile beneath it hold the same link, the press can hit the covered tile instead of the sheet.
- `bridge key` reads `K` as `k`. Use `text` instead of `bridge key` for keys that need Shift.
- In a two-key sequence such as `gg`, `]]`, or `gd`, the second character counts only if it arrives within 0.6 seconds of the first. Send both characters in one `text` call.
- The mock harness runs no hooks, so a file sent by the mock agent does not open on its own. Pass the tool call directly to `attn _hook-tool-use`, as `send me` in [markdown.drive](markdown.drive) does.
- A new server definition from `attn nav set` does not take effect until any running language server stops. Run `attn nav set` before you open the review document.
- Known fault: if the pointer is already resting on an id link when that link first draws, no card appears until the pointer moves again.

## By hand

- **Link context menu:** `bridge` has no right-click, so right-click a link with the platform's input tools. The menu offers opening the link, the browser choices for that link, and "Copy link", and each choice does what it says.
- **An agent presents a change:** this check needs a real model. Run `bun scripts/agent-bench/instance/bench.ts --instance <name> --tasks present-change --harness claude,codex`. The check passes when each agent opens a review document that `attn review check` accepts.
- **The video player (macOS):** turn on `modules_enabled` and link a recording longer than one minute as `[x](x.mp4#t=30)`. Clicking the link opens a tile that plays from 0:30. After a relaunch, the tile comes back paused at the start. While the video is paused, the app uses almost no CPU.
- **Files on an outpost** ([outposts.md](outposts.md)): from a document stored on an outpost, link a PDF, a picture, and a log file.
  - The PDF reaches the system's app as a file in the home's `file-cache`, the picture opens in the gallery, and the log opens in an editor tile that names its machine.
  - Type in the log's editor tile while something else appends to the file on the outpost. The tile reports a conflict, and the file keeps the appended text.
- **Copies of an outpost's files:** have an agent on an outpost open an ask that links a PDF and a picture, then stop the outpost's daemon so that the home cannot start it again. Both links still open, and attn displays when each copy was made.
- **A review document on an outpost:** open a review document from an agent on an outpost and press the keys to jump to a definition. The language server runs on the outpost, and running `attn nav status` on the outpost lists it.
