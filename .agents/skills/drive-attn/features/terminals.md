# Terminals

A terminal is a real PTY in a tile: what the user types and what the program
prints, with scrollback, find, links, and images. Every agent and shell runs in
one. People type, read, search, copy, and click in a terminal, while agents open
shells on their desktop's row, run commands, read output, and close them.
Terminals keep running when the app or daemon restarts.

## Sub-features

- `terminal-input`: send keys, text, and paste to the running program while keeping ⌘ shortcuts with attn.
- `dropped-files`: type the paths of files dropped on or pasted into a terminal, brought first to the terminal's machine, as is a pasted picture on another machine.
- `terminal-output`: render program output with colors, styles, and the terminal's title.
- `size-owner`: let the client the user last typed in, pointed at, or focused (app, phone, or ask shell opener) set the terminal's size, scaling smaller views to fit.
- `scrollback`: keep terminal history above the screen across relaunches.
- `find`: search the screen and scrollback with optional match case.
- `blocks`: group each command and its output into a block (with shell integration) to copy, filter, or scroll to.
- `context-menu`: right-click on macOS to copy text, commands, or output, paste, filter a block, find, or jump to a block's ends.
- `links`: ⌘-click URLs, markdown files, artifacts, or paths (a path in the tile that opens its file type while `tile_calls_enabled` is on, `file-openers` in [markdown.md](markdown.md); and ⇧⌘-click web URLs into the browser tile, or open text files in an in-terminal editor when `editor_in_terminal_enabled` is on).
- `session-ids`: mark known agent ids (with role icons on live short ids) so hovering shows the agent card and ⌘-click focuses a live agent or opens a closed agent's card.
- `id-labels`: hold ⌘L (Ctrl+Shift+L on Linux) to overlay keyboard jump letters on known ids in visible terminals and markdown, plus links and Run actions in Asks.
- `images`: draw kitty graphics images placed at cells or via Unicode placeholders.
- `shell-tile`: run a shell in its own tile, opened by a person or an agent.
- `shell-titles`: update a shell's tile and sidebar name from its running program and folder.
- `focus-terminal`: return keyboard focus to the active tile's terminal with one shortcut.
- `agent-terminals`: let agents open, list, type into, run commands in, read, wait on, and close shells without stealing focus.
- `pty-host`: run every new terminal inside one shared PTY host that outlives the app and daemon.

## How to get to it

### People

- Shortcuts (`native/crates/attn-app/src/keymap.rs`): ⌘T (`session.newTerminal`; in a browser tile a new tab, see [browser.md](browser.md)) opens the "New terminal" launcher (`native/crates/attn-app/src/picker/mod.rs`, [agent-launch.md](agent-launch.md)); ⌘` (`terminal.open`) focuses the active tile's terminal; ⌘F (`terminal.find`) opens find; ⌘C copies a selection; ⇧⌘C copies a selected block's command or selection as Markdown; ⌘=/⌘-/⌘0 resize text ([settings.md](settings.md)).
- Terminal surface (`terminal.<terminal>`, `native/crates/attn-app/src/terminal/mod.rs`):
  - Find bar (`native/crates/attn-app/src/desktop/find_bar.rs`): `terminal.<terminal>.find` ("Find", Match case, match count).
  - Block filter (`native/crates/attn-app/src/desktop/filter_panel.rs`): `terminal.<terminal>.filter`.
  - Links (`native/crates/attn-app/src/terminal/links.rs`): ⌘-click opens URLs in the system browser, docks markdown paths ([markdown.md](markdown.md)), opens `attn://artifact/<id>` in an artifact tile beside the terminal, or in the Asks panel from an ask's own terminal ([artifacts.md](artifacts.md)), or opens other paths, on any machine, as `file-links` in [markdown.md](markdown.md) says (text in a side terminal editor at the line when `editor_in_terminal_enabled` is on, alongside "Open in editor" on the agent's folder); ⇧⌘-click opens http/https URLs in the desktop browser tile ([browser.md](browser.md)).
  - Files (`native/crates/attn-app/src/desktop/file_drop.rs`): drop files on any terminal (`terminal.<terminal>.drop`), an ask's own terminal included, or paste copied files. `terminal.<terminal>.bringing` shows the progress while they are brought to another machine.
  - Right-click menu (macOS only, `native/crates/attn-app/src/desktop/terminal_menu.rs`): Copy, Copy command, Copy output, Paste, Filter block output, Find, Scroll to top of block, and Scroll to bottom of block.
- Agent and seed ids (`native/crates/attn-app/src/terminal/ids.rs`): hovering a marked agent id shows `terminal.<terminal>.agent-card` (`native/crates/attn-app/src/desktop/header_pop.rs`; ⌘I / Ctrl+Shift+I focuses it) with Enter to open a live agent, or Resume (`Enter`/`R`), Ledger (`L`), and seed (`S`) for a closed agent; ⌘-click opens a live agent, focuses a closed agent's card, or opens a seed tile ([garden.md](garden.md), [markdown.md](markdown.md)).
- Id labels (`native/crates/attn-app/src/hints.rs`): holding ⌘L (`terminal.labelIds`, Ctrl+Shift+L on Linux) overlays `terminal.<terminal>.hints` / `terminal.<terminal>.label.<n>` (and `words.<n>.hints` / `words.<n>.label.<n>` in markdown, plus clickable links and `asks.command.<n>.open` in Asks) with a target list `terminal.<terminal>.labels` (or `words.0.labels`); pressing a letter opens its card or activates the link/command. `id_labels` in Settings → Appearance chooses `lantern` or `name`.
- Tile header: "Rename session <name>", `tile.<pane>.rename`, on every session and shell tile (`native/crates/attn-app/src/desktop/view.rs`).
- Size ownership (`internal/daemon/pty_size_owner.go`): typing, moving the pointer over, or focusing a terminal in the app, on a phone, or via `wsctl attach` claims size ownership for that client.
- Where people see what agents do: agent-opened shells appear at the row's end with a pulse without stealing focus ([desktops.md](desktops.md)) and show what the agent types and runs.
- Their own shell: none (`attn terminal` requires a calling agent). Splitting, zooming, moving, and closing terminal tiles belong to [desktops.md](desktops.md).

### Agents

- `attn terminal` (`internal/catalog/content/terminal.yaml`, `cli/attn/src/commands/terminal/mod.rs`):
  - `ls [--desktop <ref> | --all] [--json]`
  - `open [--host <outpost|home>] [--down] [--desktop <ref>] [--cwd <dir>] [-- <command>]`
  - `run <terminal> "<command>" [--wait] [--timeout <seconds>] [--desktop <ref>]`
  - `send <terminal> (--text "<text>" | --keys C-c Escape Enter ...) [--desktop <ref>]`
  - `read <terminal> [--last | --scrollback [--lines <n>]]`
  - `wait <terminal> --until prompt|exit [--timeout <seconds>]` (exits 124 on timeout)
  - `close <terminal> [--desktop <ref>]` (typing into or closing a terminal on another desktop requires `--desktop`; `move` is in [desktops.md](desktops.md))
- `/mcp` tools: `terminal_ls`, `terminal_open` (`command` as list), `terminal_run` (returns last block id, does not wait), `terminal_send` (`keys` as list), `terminal_read` (`mode: last`), `terminal_move`, and `terminal_close` (`terminal_wait` is not offered).
- `attn agent peek <session>` reads another agent's screen ([agent-state.md](agent-state.md)).
- Prompts: `attn skill --reference terminal` (`internal/prompts/content/skills/attn/references/terminal.md`) and capability index (`internal/prompts/content/skills/attn/SKILL.md`).

### Triggers

- New terminals start in the shared PTY host (failing with reinstall guidance when unavailable, `internal/daemon/pty_settings.go`), and the app attaches each terminal only while its tile is drawn (`native/crates/attn-app/src/terminal/mod.rs`).

## Driving it

Preconditions:

- Use the baseline instance with its app, launched as [../SKILL.md](../SKILL.md) says, then `bridge wait '{"target":{"key":"sidebar"}}'`. `bridge state '{"of":"connection"}'` reads `"Connected"`. On Linux, run every command that reaches the app inside one `xvfb-run -a -s '-noreset -screen 0 2560x1440x24' bash -c '…'` so the display outlives each step. The chords below are the Linux ones where they differ. On macOS, ⌘T is `mod+t`, find `mod+f`, the focus key ``mod+` ``, paste `mod+v` and the desktop keys `mod+1` and `mod+2`.
- Use a shell on your machine with OSC 133 shell integration (fish, zsh or bash). `run --wait`, `read --last` and `wait --until prompt` need that integration.
- Make a proof folder with `P=$(mktemp -d /tmp/drive-attn-terminals.XXXX) && echo "export P=$P" >> $DRIVE_ENV`, and a link fixture inside the checkout with `L=$PWD/README.md && echo "export L=$L" >> $DRIVE_ENV`.
- Make an agent folder with `A=$(mktemp -d /tmp/drive-attn-terminals-agent.XXXX) && echo "export A=$A" >> $DRIVE_ENV`, and save this fixture as `$A/.attn-mock-agent.json`:

```json
{"version": 1, "turns": [
  {"includes": "term-open", "actions": [
    {"type": "attn", "args": ["terminal", "open", "--", "echo", "drive-attn-open"]}]},
  {"includes": "term-list", "actions": [
    {"type": "attn", "args": ["terminal", "ls"]}]},
  {"includes": "term-run", "actions": [
    {"type": "capture", "name": "t", "pattern": "term-run (\\S+)"},
    {"type": "attn", "args": ["terminal", "run", "{{t}}", "echo drive-attn-run", "--wait"]}]},
  {"includes": "term-read", "actions": [
    {"type": "capture", "name": "t", "pattern": "term-read (\\S+)"},
    {"type": "attn", "args": ["terminal", "read", "{{t}}", "--last"]}]},
  {"includes": "term-keys", "actions": [
    {"type": "capture", "name": "t", "pattern": "term-keys (\\S+)"},
    {"type": "attn", "args": ["terminal", "send", "{{t}}", "--text", "sleep 30"]},
    {"type": "attn", "args": ["terminal", "send", "{{t}}", "--keys", "Enter"]},
    {"type": "attn", "args": ["terminal", "send", "{{t}}", "--keys", "C-c"]},
    {"type": "attn", "args": ["terminal", "wait", "{{t}}", "--until", "prompt", "--timeout", "10"]}]},
  {"includes": "term-close", "actions": [
    {"type": "capture", "name": "t", "pattern": "term-close (\\S+)"},
    {"type": "attn", "args": ["terminal", "close", "{{t}}"]}]}
]}
```

- Save this reader as `$P/mouse-reader.sh`. It turns on SGR mouse tracking and prints each byte it reads, ESC as `ESC`, until `q`, and numbers each report after its last byte:

```bash
stty raw -echo
printf '\033[?1000h\033[?1006hREADY\r\n'
reports=0
while IFS= read -rs -n1 c; do
  case "$c" in
    $'\e') printf 'ESC' ;;
    q) break ;;
    M|m) reports=$((reports + 1)); printf '%s #%d\r\n' "$c" "$reports" ;;
    *) printf '%s' "$c" ;;
  esac
done
printf '\033[?1000l\033[?1006l'
stty sane
printf '\r\nDONE\n'
```

- Start the agent on the current desktop with `wsctl add-session --cwd $A --agent claude --label term-agent --id term-agent --place`. `<agent>` is its `runtime_id` in `wsctl list`.

- **A shell from the keyboard.** Press `sidebar.session.term-agent` to put the agent on screen. Press `mod+shift+t`: `bridge wait '{"target":{"key":"new-session"}}'` answers, and `new-session.title` reads "New terminal". Type `<A>/` into `new-session.path.field`, `<A>` written out, and press `Enter`. `bridge wait '{"target":{"key":"new-session"},"gone":true}'` answers. `wsctl list` shows a new entry with `"agent": "shell"` on the current desktop. Call its id `<shell-id>`, its tile `<pane>` and its terminal `<shell>`, the `runtime_id` in `wsctl list`. `bridge wait '{"target":{"key":"terminal.<shell>"}}'` answers with the terminal's box.
- **Type and read.** Run `bridge press '{"target":{"key":"terminal.<shell>"}}'`, `bridge type '{"text":"cd <P>"}'`, `<P>` written out, and `bridge key '{"chord":"Enter"}'`. Type `bash -c 'echo native-$((40 + 2))'` and press `Enter`, so a fish login shell runs it too. `bridge state '{"of":"terminal:<shell>","includes":"native-42"}'` waits for the rows the window drew, and one row reads `native-42` alone. `wsctl screen --id <shell>` shows the same screen from the daemon.
- **Scroll, select and copy.** Type `for i in $(seq 1 200); do echo line-$i; done` and press Enter. Run `bridge scroll '{"target":{"key":"terminal.<shell>"},"dy":-400}'`: `bridge state '{"of":"terminal-view:<shell>"}'` reads a `scrolled_back` above 0. Run `bridge drag '{"target":{"key":"terminal.<shell>"},"at":[0.01,0.3],"by":[60,40]}'`: `terminal-view` lists `Wash` overlays on the dragged rows, and `copies` holds their `line-` text. Scroll back down with `dy` `4000`.
- **Blocks.** Press the terminal, type `echo block-one` and press Enter. Find the row that reads `block-one` alone in `bridge state '{"of":"terminal:<shell>"}'`, and run `bridge press` on the terminal with `at` `[0.01, (<row> + 0.5) / <rows>]`, `<rows>` the terminal's rows: `terminal-view` reads a `block` id and lists `Outline` overlays from the command's row through the output's. On Linux, `bridge key '{"chord":"ctrl+alt+c"}'` copies the block's command, and `ctrl+shift+v` pastes `echo block-one` on the prompt; press Ctrl-U to clear it. On macOS, ⇧⌘C and ⌘V do the same, and a right-click opens the menu with Copy, Copy command, Copy output, Paste, Scroll to top of block and Scroll to bottom of block.
- **Copy as Markdown.** Type `printf 'plain \033[1mbold\033[0m \033[32mgreen\033[0m\n'` and press Enter. Find the row that reads `plain bold green` and drag across it with `bridge drag`, `at` on that row and `by` `[300,0]`. On Linux, `bridge key '{"chord":"ctrl+alt+c"}'` copies the selection as Markdown, and `ctrl+shift+v` pastes ``plain **bold** `green` `` on the prompt; press Ctrl-U to clear it. On macOS, ⇧⌘C and ⌘V do the same.
- **Filter a block (macOS).** Type `seq 1 60` and press Enter. Right-click a row of its output and pick Filter block output: `terminal.<shell>.filter.field` holds the keyboard. Type `1`: `bridge find '{"target":{"key":"terminal.<shell>.filter.count"}}'` reads `15 lines`, and the panel lists `terminal.<shell>.filter.line.<n>` for each, the matches washed yellow. Press `terminal.<shell>.filter.line.11`: the view scrolls so `12` is its top row. Press `terminal.<shell>.filter.case`, then Escape in the field: the panel goes and typing reaches the shell again. Opening find closes the filter, and opening the filter closes find.
- **Find.** Type `for i in 1 2 3; do echo find-$i-native; done` and press Enter. Press `ctrl+shift+f` on Linux or `mod+f` on macOS: `bridge wait '{"target":{"key":"terminal.<shell>.find.field"}}'` answers and the field holds the keyboard. Run `bridge type '{"text":"NATIVE"}'`: `bridge state '{"of":"terminal-view:<shell>"}'` lists `#f5c542` washes over each match, the newest at alpha 153, and `bridge find '{"target":{"key":"terminal.<shell>.find.count"}}'` reads `4/4`: three outputs and the command line that printed them. `bridge key '{"chord":"Enter"}'` steps to `3/4`, and `shift+Enter` back to `4/4`. Press `terminal.<shell>.find.case`: Match case leaves `0/0`. Press `Escape`: the bar and the washes go, and typing reaches the shell again. Letters match whatever their ASCII case; a non-ASCII letter matches only its own case.
- **⌘-click a markdown path.** The terminal resolves a relative path against the folder the shell started in, `<A>`, not against where it has since moved to, so print an absolute path. Type `echo <L>`, `<L>` written out, and press `Enter`. Find the last row that reads `<L>` in `bridge state '{"of":"terminal:<shell>"}'`. Run `bridge hold '{"mods":"mod"}'`, `bridge press` on the terminal with `at` on that row, then `bridge hold '{"mods":""}'`. A markdown tile docks: `wsctl list` holds a `tile_kind` of `markdown` whose `tile_params` is `<L>`. The docked tile can become the active tile, so press `terminal.<shell>` to put typing back in the shell before the steps below.
- **Links.** Put a stub `xdg-open` that appends its argument to `$P/opened.txt` first on the `PATH` the app launches with, so a click records the link instead of opening a browser; on macOS, click only paths. Make `$P/src/main.go`, press the terminal, type `clear; printf "see https://example.test/live and src/main.go:3\n"` and press Enter. `bridge hover` over the URL with `at` on its row: `terminal-view` lists an `Underline` overlay over the URL's columns, and none once the pointer moves off. Run `bridge hold '{"mods":"mod"}'`, `bridge press` on the URL, then `bridge hold '{"mods":""}'`: `opened.txt` holds `https://example.test/live`. Do the same on `src/main.go:3`: an editor tile opens `$P/src/main.go`, and `opened.txt` gains no line. A plain press opens nothing.
- **Drop a file.** Type `cat ` and run `bridge drop '{"target":{"key":"terminal.<shell>"},"files":["<file>"]}'`: the file's path stands on the command line, quoted for the shell when it needs quotes, with a space after it and no Enter. `bridge paste '{"files":["<file>"]}'` does the same. In a shell on an outpost, the notice `terminal.<shell>.bringing` shows the progress of a large file, and the typed path is in the outpost's `file-cache`; there, `bridge paste '{"image":"<png>"}'` types the path of a `pasted-screenshot.png`, where a shell on the app's own machine gets Ctrl-V.
- **Focus the terminal.** Press `tile.<pane>.rename`: the rename field holds the keyboard. Press ``mod+shift+` ``, then type `echo focus-back` and press `Enter`: `state` of `terminal:<shell>` with `includes` `focus-back` answers, so the keys reached the shell. Pressing the current desktop's sidebar row does not take typing from the terminal.
- **Shell titles.** Type `sleep 5` and press `Enter`. While the command runs, `bridge find '{"target":{"key":"sidebar.session.<shell-id>"}}'` names `sleep`. After the command ends, the folder's name returns.
- **Rename a shell.** Press `tile.<pane>.rename`, named "Rename session <name>": the rename field takes the keyboard with the old name selected. Type `build-shell` and press `Enter`. `wsctl list` shows the session's `label` as `build-shell`, and `sidebar.session.<shell-id>` names it.
- **An agent opens a shell.** Press `sidebar.session.term-agent`. Run `wsctl input --id <agent> --text "term-open" --enter`. `./attn agent peek term-agent` shows a terminal id, `<t>`. A tile opens beside the agent: `wsctl list` shows a new `"agent": "shell"` entry on the desktop, `bridge state '{"of":"desktops","includes":"<t>"}'` answers, and `bridge state '{"of":"window"}'` keeps `on_screen` on `term-agent`. `wsctl screen --id <t>` shows `drive-attn-open` printed below the command.
- **The agent lists, runs and reads.** Run `wsctl input --id <agent> --text "term-list" --enter`: peek shows the header `ID NAME AGENT STATE DESKTOP POSITION OPENED BY` and a row whose ID is the first 8 characters of `<t>` and whose OPENED BY is `term-agent`. Run `wsctl input --id <agent> --text "term-run <t>" --enter`: peek shows `drive-attn-run`. Run `wsctl input --id <agent> --text "term-read <t>" --enter`: peek shows `drive-attn-run` again, the last block's output.
- **Keys and a wait.** Run `wsctl input --id <agent> --text "term-keys <t>" --enter`. Peek shows `done` with no error. Re-read `wsctl screen --id <t>` until it shows `sleep 30` interrupted and a fresh prompt, with a deadline that fails the run.
- **The agent closes it.** Run `wsctl input --id <agent> --text "term-close <t>" --enter`: the tile goes, and `wsctl list` no longer holds `<t>`.
- **The other flags.** Make a second agent folder `B` and save a fixture in it whose turns run `terminal ls --all --json`, `terminal open --down --host home --desktop 1 --cwd <B>`, `terminal run {{t}} "echo t2-run-out" --wait --timeout 10 --desktop 1`, `terminal read {{t}} --scrollback --lines 5`, `terminal read {{t}}`, `terminal close {{t}} --desktop 1`, and `terminal send {{t}} --text exit --desktop 1`, `send --keys Enter --desktop 1` and `terminal wait {{t}} --until exit --timeout 10`, with `<B>` written out. Give each turn an `includes` that no other turn's prompt contains. Start it with `wsctl add-session --cwd $B --agent claude --label term-agent2 --id term-agent2 --place` and send each turn's prompt. `ls --all --json` lists every terminal with `terminal_id` and `opened_by`. `open` puts the shell below the agent, with the folder `<B>`. `run` shows `t2-run-out`. Both reads show the command and its output. `close --desktop 1` and the `exit` turn each remove the shell from `wsctl list`. Start a third agent whose fixture runs `terminal ls --desktop 1`: it lists the desktop's terminals.
- **What agents read.** `./attn skill --list` names `terminal`, `./attn skill --reference terminal` prints `# Terminals`, and `./attn skill` names `terminal` in the attn map.
- **The person's shell has no session.** Run `./attn terminal ls` from the instance shell. It exits 1 with `terminal: caller rule: attn terminal requires a live calling agent; run it inside an attn agent session`. `./attn terminal --help` prints the usage and exits 0.
- **Another client sets the size.** Press `terminal.<shell>`, type `stty size`, press `Enter`, and note the tile's size in `wsctl screen --id <shell>`. Start a second client in the background and keep its PID: `wsctl attach --id <shell> --cols 50 --rows 30 --text "stty size" --enter & PHONE=$! && echo "export PHONE=$PHONE" >> $DRIVE_ENV`. `wsctl screen --id <shell>` shows `30 50`, and the tile draws the 50x30 terminal scaled to fit. Press `terminal.<shell>` and type `stty size` and `Enter`: the tile's size shows again. Stop the second client with `kill -INT $PHONE`, the PID you captured.
- **Images.** Save a script `$P/kitty-image.py` that writes a 96x48 RGB gradient as kitty escapes, `\033_Ga=T,q=2,f=24,s=96,v=48,i=7,m=1;<base64>\033\\`, 4096 base64 bytes per escape with `m=0` on the last, then `after image`. Press the terminal, type `clear; python3 <P>/kitty-image.py` and press Enter, then wait for `after image` with `state` and `includes`. `terminal-view` lists one `images` entry with `image` 7 at `row` 0, `col` 0, `pixels` `[96, 48]`, and `bridge shot` shows the gradient above `after image`: blue to magenta across, cyan to yellow down. Type `clear; python3 <P>/kitty-image.py; seq 101 160` and press Enter: the entry's `row` goes negative and the shot shows no image. `bridge scroll` with `dy` `-3000` brings it back at `row` 0. Scroll down, then have the script place the same image with `z=-1` and `C=1`, so the cursor stays on the image's first row, and print `text over the image`: the entry reads `z` -1, and the shot shows the text drawn over the gradient. Then write `$P/kitty-placeholders.py` to send image 8 as a virtual placement (`U=1,c=8,r=2`) and write two rows of eight U+10EEEE cells with row and column diacritics, then `after placeholders`. Type `clear; python3 <P>/kitty-placeholders.py` and press Enter: `images` lists two entries for image 8 on consecutive rows at `col` 0, each `source` the full width and half the height, and the shot shows the image on those rows with no boxes. Scroll it into the history and back: it stays on its cells. Type `clear`: the entries go. `includes` matches only text, so read `images` from the full state.
- **A program writes the clipboard.** Press the terminal, type `printf "\033]52;c;$(printf osc52-live | base64)\a"` and press Enter. On Linux, `bridge key '{"chord":"ctrl+shift+v"}'` pastes, and the prompt row ends in `osc52-live`.
- **Ids of agents and seeds.** Start `wsctl add-session --cwd $A --agent claude --label id-live --id <uuid> --place` and another, `id-closed`, with its own `--id <uuid>`, plant a seed, and close `id-closed` with `./attn agent close <id> -m "done" --source-session <id>`. Take each agent's short id from `./attn session show <id>`. Press the shell's terminal and echo the two short ids, the first 8 hex digits of one, the seed id, `ag-zzzzzz` and `1d4e6f90`, one per line. `terminal-view:<shell>` lists an `Underline` overlay over each known id, none over `ag-zzzzzz` or `1d4e6f90`. To see a role icon, start an agent with a role with `./attn delegate` and echo its short id: `terminal-view` lists a `Sprite(role-…)` overlay over the three columns of `ag-`, its `Underline` starts after them, and a drag over the id copies it with its `ag-`. Wait until nothing moves (`bridge at_rest`), because a row that shifts under a computed `at` sends the press to the card. `bridge hover` on the live id, `at` its row and columns: `terminal.<shell>.agent-card.picked.name` is named `id-live`. On the closed id: `.picked.state` starts with `closed`, and `.picked.r` and `.picked.l` are named for Resume and the ledger. Run `bridge hold '{"mods":"mod"}'`, `bridge press` on the closed id and `bridge hold '{"mods":""}'`: the card holds the keyboard. Press `l`: the ledger opens with the short id as its query and shows the row, and its saved filters stay as they were. Close it, open the card again and press Enter: `./attn agent list` lists `id-closed` again. ⌘-click the live id: `bridge state '{"of":"window"}'` shows it `on_screen`. ⌘-click the seed id: a seed tile opens beside the agent. Echo the seed's slug (`./attn seed show <id>` prints it), `built-in` and `--<slug>`: only the bare slug is underlined, and ⌘-click on it opens the same seed.
- **Hold for labels.** With the live id and the seed id on the screen, run `bridge hold '{"mods":"mod+shift"}'` (`mod` on macOS), then `bridge key '{"chord":"mod+shift+l"}'` (`mod+l`): `terminal.<shell>.hints` holds one note per marked id, such as `S id-live, idle`, and `terminal.<shell>.labels` lists each target once. Run the same `key` again: nothing changes. `bridge hold '{"mods":""}'`: `terminal.<shell>.hints` goes. Hold again and press `mod+shift+s` (`mod+s`): `terminal.<shell>.agent-card` opens, and stays when you let go. Press Escape: it goes, and what you type reaches the shell, whose rows never changed. Run `./attn settings set id_labels name`, hold again, and `terminal.<shell>.labels` is missing: each label reads its target's name in place. Set it back to `lantern`.
- **A program that tracks the mouse.** Type `bash <P>/mouse-reader.sh`, `<P>` written out, press Enter, and wait for `READY` with `state` and `includes`. Press the terminal again: wait for `#2`, which the reader prints only once the release is whole, and the rows hold `ESC[<0;<col>;<row>M #1` and `ESC[<0;<col>;<row>m #2`, the press and its release. Run `bridge scroll '{"target":{"key":"terminal.<shell>"},"dy":60}'`: wait for `#3`, and a row holds `ESC[<65;<col>;<row>M #3`, the wheel turning down. Run `bridge scroll '{"target":{"key":"terminal.<shell>"},"dx":10}'`: wait for `ESC[<67;` with `state` and `includes`, the wheel turning right. Type `q` and wait for `DONE`.
- **Hidden terminals.** Open a shell on desktop 1 that prints `while :; do date; sleep 0.2; done`, then press `mod+shift+2`: the app lets go of the hidden terminal. Press `mod+shift+1` and type `echo back` at once: the tile shows the daemon's current screen, then `back`.
- **Shared PTY host.** On a fresh instance start a shell with `mod+shift+t` as above: `sh -c 'ps -o comm= -p $(ps -o ppid= -p $PPID)'` typed in it prints `attn-pty-host`. Start the daemon with `ATTN_PTY_HOST_BINARY` naming a file that does not exist and delete `<data>/pty-hosts`: a new shell fails to start, and the error says the shared terminal host is unavailable and to reinstall attn. `pty-host/AGENTS.md` holds the upgrade and measurement scripts.
- **An older terminal build.** Run this step last, on its own instance, because it replaces the instance's daemon. Start a session `older`. Then `./attn instance stop-app` and `./attn daemon stop`. Build a daemon whose snapshot format differs into the instance: `B=$HOME/.local/share/attn-<name>/bin`, then `eval "$(make -n build SNAPSHOT_FORMAT=next-format | grep '^go build.*\./cmd/attnd' | sed "s|-o \"./attnd\"|-o \"$B/attnd.next\"|")"` and `mv "$B/attnd.next" "$B/attnd"`. Start it with in-place upgrades off: `ATTN_WORKER_INPLACE_UPGRADE=0 "$B/attn" daemon ensure`. Once PTY recovery has run, `wsctl list` shows `"terminal_build_stale": true` for `older`. Launch the app and press the session: `bridge wait '{"target":{"key":"session.older.stale-build"}}'` answers, and the notice offers its own "Reload session" button, `session.older.stale-build.reload`, beside Dismiss. Press `session.older.stale-build.dismiss`: the notice goes and stays away for the rest of the run.
- **Restart keeps it.** Run `./attn instance stop-app`, then launch as above. `bridge wait` finds `terminal.<shell>` again, `state` with `includes` `native-42` shows the earlier output, and `wsctl list` shows the same `runtime_id` values. Then restart the daemon: `./attn instance stop-app`, `"$(./attn instance resolve --field appDaemon)" daemon stop` and launch again. `attn.pid` names a new daemon, and `wsctl list` and `state` of `terminal:<shell>` show the same terminals and text.
- **Proof.** In `$P`, keep each `./attn` and `wsctl` command's output and exit code, each `bridge state` answer, `wsctl screen` after typing, and `./attn agent peek term-agent` after each agent step. Capture `bridge shot '{"path":"<P>/terminal.png"}'` after the mouse step, with `<P>` written out. The shot shows the terminal's text. Name each file for its way in, such as `terminals-agent-run-peek.txt`. The `native-terminal-core` scenario runs the shell, type and read, and mouse steps, all but the sideways turn, and takes the same shot.

## Contexts

- **Durability across restarts**: an app or daemon restart leaves every terminal running in the PTY host, and the tile comes back with its screen and scrollback. After a machine restart, attn brings back the sessions it can resume and reaps the rest.
- **Linux**: the PTY host and `attn terminal` run the same where the daemon and CLI run on Linux. Plain Ctrl+letter belongs to the shell there, so app keys add Shift or Alt: Ctrl+Shift+T new shell, Ctrl+Shift+` focus the terminal, Ctrl+Shift+F find, Ctrl+Shift+L id labels, Ctrl+Shift+C copy, Ctrl+Alt+C copy a block's command, Ctrl+Shift+V paste. The right-click menu opens on macOS only.
- **Outposts**: `attn terminal open --host <outpost>` starts a shell on an outpost, and an agent's terminals default to its own machine. The home decides who owns an outpost terminal's size, and the size travels to the outpost as any resize does. While the host is offline, the tile stays, attn sends no typing, and a ⌘-click on a path says in a notice why the file cannot open.
- **Profiles**: every `attn terminal` target belongs to the caller's profile. `attn terminal` does not find a terminal in another profile.
- **Performance and idle cost**: a terminal that prints nothing costs nothing. Floods hit back pressure instead of growing memory. The app attaches only the terminals it draws, and hidden terminals release their drawing surface. Measure rendering changes with `docs/internal/perf-testing.md`, and export `attn debug input --tail 0` when typing stops working.
- **Harnesses**: Claude Code, Codex and plugin harnesses each run in a terminal the same way, and `attn terminal` works from any of them. Shared Codex can show one session in several tiles. Then a session id is ambiguous, and the agent passes a terminal id.
- **A program that is not reading**: input waits in that terminal's own queue, so a paste into a stuck program never slows other terminals. Past the 16 MiB limit, writes are refused: the tile flashes and warns that keys may not have been sent, and `attn terminal` and the daemon log name the limit. Keys typed after a stuck paste wait behind it, Ctrl-C included, so closing the tile is the way out. Agent deliveries (annotations and inbox rings) fail and withdraw if the terminal does not accept them within 5 s.
- **Keyboard and native input**: plain keys go to the program. ⌘ keys stay with attn, except ⌘C, which copies. ⌘` returns typing to the active tile after focus moves elsewhere. AppKit takes ⌘. before any view, so the countdown key is a File menu item, and the terminal never receives ⌘.
- **Accessibility**: the terminal that holds the keyboard is the accessibility focus, named by its tile's title and agent state ("Shell · idle"), with its screen as one line per row and the caret at the cursor (`selection` in `bridge tree`). Once output pauses for 0.3 s, VoiceOver hears newly written lines (including the prompt row when shell integration marks a prompt, and excluding screens restored by attach/reconnect or unfocused windows/layers). The text is built only while a screen reader reads the tree.
- **Compatibility across versions**: an update hands running terminals to the new host build, and a tile shows a notice when its terminal still runs an older build.

## Tests

- Wire: `native/crates/attn-app/tests/wire/terminal*.rs`, `native/crates/attn-app/tests/wire/dropped_files.rs`, `internal/daemon/pty_*_wire_test.go`, `internal/daemon/pty_input_bench_test.go`, `internal/daemon/terminal_identity_wire_test.go`, `internal/daemon/stopped_terminal_wire_test.go`, `internal/daemon/kitty_wire_test.go`, `internal/daemon/attach_revive_wire_test.go`, `internal/daemon/screen_snapshot_wire_test.go`, `internal/daemon/session_input_wire_test.go`, `internal/daemon/shell_*_wire_test.go`.
- Stack: `cmd/attnd/terminal_stack_test.go`, `cmd/attnd/agent_tools_terminal_stack_test.go`, `scripts/verify-terminal-move.sh`, `cmd/attnd/terminal_close_stack_test.go`, `cmd/attnd/terminal_recovery_stack_test.go`, `cmd/attnd/terminal_reload_stack_test.go`, `cmd/attnd/pty_*_stack_test.go`, `cmd/attnd/shell_titles_stack_test.go`.
- Scenario: `native-terminal-core`.
- Kernel: `native/crates/attn-term/tests/*.rs`, `native/crates/attn-client/tests/frame.rs`, `internal/daemon/pty_forward_bench_test.go`, `internal/pty/*_test.go`, `internal/ptybackend/*_test.go`, `internal/ghosttyvt/*_test.go`.

## Gotchas

- `attn terminal` needs a session. From the instance shell every verb but `--help` exits 1 with the caller rule. Drive `attn terminal` through the mock agent.
- ⌘T opens the launcher dialog with the shell chosen, also on an empty desktop. ⌘T does not start a shell until you confirm a folder with Enter. The field starts empty with the newest recent highlighted, so Enter before you type starts the shell in that recent.
- The find count counts matches on screen rows, so a command line that wraps at the tile's width no longer matches its own text. Keep typed commands short.
- A mock turn matches the first turn whose `includes` the prompt contains, so a turn `t2-ls` also takes the prompt `t2-lsd`.
- `attn terminal ls` prints each terminal's first 8 characters as its ID. `open` prints the whole id. Either works as a target while the id names one terminal.
- `term-keys` sends Ctrl-C right after Enter. If the interrupt lands before the shell starts `sleep 30`, the command runs on and the screen never shows the interrupt. Run the turn again.
- `send --text` writes bytes and presses no Enter. Follow it with `send --keys Enter`, or use `run` for a shell command.
- `open -- <command>` and `run --wait` need OSC 133 marks. A shell without them, or `ATTN_NO_SHELL_INTEGRATION`, makes `open --` refuse before opening and leaves `run --wait` and `read --last` without blocks. `run` also needs the shell at its prompt.
- An agent may type into or move a shell freely. An agent may type into or move another agent only when one of these is true: the target is the caller, the target is below the caller in the delegation chain, or the caller is the chief. A refusal names the rule.
- ⌘-click on a URL opens the system browser on your machine. Put the stub `xdg-open` first on `PATH` on Linux, and on macOS ⌘-click only paths. Where the app runs no browser pages, as on Linux, and in a terminal in the Asks panel, ⇧⌘-click does what ⌘-click does.
- `bridge state` with `includes` matches only text, so read a terminal's `images` from the full `terminal-view` state.
- `wsctl input` counts as the user typing, so rings to that terminal wait 30 seconds after the input.
- `wsctl input` never asks for a size, so it never takes the size from the app. Use `wsctl attach`, which asks for one and stays connected, to hold a second client's size. Moving the pointer over the tile takes the size back for the app, so keep the pointer off the tile until the step presses it.
- Working but wrong: ⌘` is labeled "Focus utility terminal", but there is no utility terminal, and ⌘` puts typing back in the active tile. Drawn-only streaming applies to every terminal at once.
