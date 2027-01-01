# Terminals

A terminal runs a shell, an agent, or any other program in a tile, and shows what the program prints. You can type into it, scroll back, find words, copy text, and open files, links, and ids shown in the terminal. Agents can open shells of their own beside yours, run commands in them, and read the output. Every terminal keeps running when the app or the daemon restarts.

- **People:**
  - `session.newTerminal` opens the launcher with a terminal already chosen ([agent-launch.md](agent-launch.md)). The split keys open a shell at once, and [desktops.md](desktops.md) covers how attn places the tile on the desktop.
  - `terminal.open` returns keyboard focus to the active tile's terminal. If a form such as session rename is open, that form keeps keyboard focus.
  - `terminal.find` searches the terminal's screen and history.
  - Clicking a command's output selects the command together with its output. With a command selected, the copy key copies both the command and its output, while the Markdown copy key copies only the command. When you select words instead, the Markdown copy key keeps bold text and colors.
  - Right-clicking opens a menu that lets you copy a command or its output, filter the output, and scroll to the top or bottom of the output. On an id or an attn link, the menu also offers **Copy ID** and **Open agent** or **Open seed**.
  - Clicking the letters of an id copies its short form. Clicking the role icon over an id's prefix, or a link to an agent or a seed, opens it. A link whose words are the id copies it instead.
  - Holding the modifier key and clicking opens a link, a path, or an id. Pointing without clicking underlines a link or a path, and shows a card for an agent or a seed. `session.details` then moves keyboard focus to that card.
  - Holding `terminal.labelIds` puts a letter on each id on screen, and pressing that letter opens the id's card. Pressing the `terminal.labelIds` key again while the modifiers stay held turns the letters to copying ids, and once more turns them back. The same key labels the links and commands of an ask ([asks.md](asks.md)). **Settings → Appearance → Id Labels** picks between Lantern, which lights up each id and lists the ids in a corner, and Name in place, which writes each name over its id.
  - Dropping a file on a terminal, or copying and pasting a file into it, types the file's path onto the command line.
  - The rename button in the tile's header renames the session.
- **Agents:** agents use `attn terminal` or the `terminal_*` tools to list, open, type into, run commands in, read, and close terminals. `attn skill --reference terminal` prints the rules for whose terminal an agent may type into. `attn agent peek` reads an agent's screen ([agent-state.md](agent-state.md)).
- **Triggers:** none.

## Differs

- **What a path opens:** opening a file path follows the same rules as a file link in a document ([markdown.md](markdown.md)), and opening a folder opens it in the system's file manager. When `editor_in_terminal_enabled` is on, a text file other than markdown opens in the user's editor inside a new terminal instead.
- **Relative paths:** attn resolves a relative path from the folder where the terminal started, not from the folder where the shell is now.
- **Links:** a web link opens in the system's browser, or in the browser tile on macOS when Shift is held as well ([browser.md](browser.md)). An `attn://artifact/` link opens the artifact ([artifacts.md](artifacts.md)). A program can link words to a seed or a session with OSC 8, as `attn://seed/<id>`, `attn://session/<full id>`, or the same after `http://attn.localhost/#`. attn opens such a link itself and never sends it to a browser.
- **Ids:** attn marks the ids of agents and seeds that the profile knows, along with a seed slug of two words or more while only one seed has that slug. Clicking an id with the modifier held opens a live agent or a seed. For a closed agent, that click moves keyboard focus to the agent's card, where Return resumes the agent and `L` shows it in the ledger ([ledger.md](ledger.md)).
- **Names:** a shell uses the name of its running program when one is running, and otherwise uses the name of its folder. Once the user or an agent sets a name, that name stays.
- **Size (`size-owner`):** a terminal has one size, set by whichever client the user last typed in, pointed at, or gave keyboard focus to: the app, a phone, or an ask showing the terminal. Every other view draws that same screen scaled to fit.
- **Command marks:** selecting a command requires a shell that marks its commands, and so do an agent's `run --wait`, `read --last`, `wait --until prompt`, and `open` with a command. attn sets up command marking for fish, zsh, and bash. Setting `ATTN_NO_SHELL_INTEGRATION` turns command marking off.
- **Programs that read the mouse:** when a running program reads the mouse, clicks, drags, and scroll-wheel events go to the program. attn keeps two kinds of press, from press to release: a left or right press that starts on an id or on a link to an agent or a seed, and a press with the modifier held on any link or path. Holding Alt leaves the press to a selection, even on an id, so dragging with Alt selects words in an agent's terminal ([annotations.md](annotations.md)).
- **A program that does not read:** when a program does not read input, what the user types waits for that program without slowing down any other terminal. Past 16 MiB of waiting input, attn refuses further input, flashes the tile, and says how many keys may be lost. Because Ctrl-C waits behind the earlier input, close the tile to get out.
- **Linux:** on Linux, plain Ctrl plus a letter belongs to the running program, so attn's shortcuts add Shift or Alt. The window draws its own right-click menus there, because Linux has no native ones.
- **Restart:** all terminals run in one shared host process that outlives both the app and the daemon, so each terminal comes back with its process, its screen, and its history. After the machine restarts, attn resumes the sessions that can resume ([agent-state.md](agent-state.md)).
- **Outposts:** shells that an agent opens run on the agent's own machine unless `--host` names another machine. When you drop a file on an outpost's terminal, attn copies the file to the terminal's machine first. While that machine is offline, the tile stays open and attn sends no typing.
- **Profiles:** `attn terminal` finds only the terminals of the caller's profile.
- **Shared Codex:** one session can show in several tiles at once. When it does, an agent must name the terminal's id rather than the session's id ([shared-codex.md](shared-codex.md)).
- **Accessibility:** the terminal with keyboard focus is named by its tile and its agent's state, and its value is the screen, one line per row. VoiceOver hears new lines once output pauses. While a screen reader runs, the terminal offers to copy the short id of each agent or seed that the screen names, and to open it by name.
- **Idle cost:** the app draws only the terminals on screen, and a terminal that prints nothing costs nothing.

## Traps

- A person's own shell cannot use `attn terminal`. Every subcommand except `--help` needs a live agent as the caller.
- `attn terminal ls` prints the first eight characters of each id, while `open` prints the full id. Both forms work as a target.
- `send --text` does not press Enter. Send Enter separately, or use `run`.
- `bridge` has no target for a specific span of text inside a terminal. In [terminals.drive](terminals.drive), `on_words` presses, hovers, or drags on matching text, and `follows` presses it with the modifier held.
- The row that holds your typed command also contains the words that the command is about to print, so matching text on screen can match the command itself. Run a script that prints the words instead, or check an entire row.
- Pictures and marks appear in `bridge state` for `terminal-view:<terminal>`, not in the text of `terminal:<terminal>`.
- A terminal tile runs the machine's login shell, so any command you run in it must work in fish as well as in zsh.
- `wsctl input` counts as the user's typing, but never takes ownership of the terminal's size. `wsctl attach` does take the terminal's size until the pointer or a key returns to the app's tile.
- `terminal.open` is listed as "Focus utility terminal", even though there is no such terminal.

## By hand

- **The right-click menu:** run `seq 1 60`, right-click its output, and pick "Filter block output". Type `1`: the panel counts 15 lines. Click a line, and the terminal scrolls to it. The other menu items copy the command or its output, paste, open find, and scroll to the top or bottom of the output.
- **A file for an outpost** ([outposts.md](outposts.md)): drop a large file onto a shell running on an outpost. The tile shows progress and then types a path that exists on the outpost. Pasting a picture into an outpost shell also types a path on the outpost.
- **A shell on an outpost:** have an agent run `attn terminal open --host <outpost>`. The shell runs on the outpost, and while the outpost is offline, clicking a path says why the file cannot open.
- **A missing terminal host:** in a disposable instance, stop the daemon, delete `pty-hosts` from its data folder, and start the daemon with `ATTN_PTY_HOST_BINARY` pointing to a file that does not exist. Starting a new shell fails with an error telling you to install attn again.
- **An older terminal build:** a terminal started by an older daemon shows a notice with "Reload session". To reproduce the notice, build a daemon with `SNAPSHOT_FORMAT` set to a different value and start it with `ATTN_WORKER_INPLACE_UPGRADE=0` over a running session.
