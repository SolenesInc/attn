# Terminals

Use `attn terminal` inside an attn agent to open terminals, inspect them, type into them, wait for a command or terminal to finish, move terminals between desktops, and close shells.

## Placement and lifetime

`attn terminal open` keeps the user's focus where it was. A terminal goes to the end of the desktop's row. `--down` stacks it below you, or below the terminal you most recently opened in your column. `--desktop <ref>` opens it on that desktop, and with `--down` it stacks below that desktop's active tile. attn creates a missing numbered `--desktop`. `--cwd <dir>` selects the directory on the target machine.

`attn terminal open` defaults to your session's machine and directory. `--host <name|id>` names another machine, ignoring case, and `--host home` selects the home. A name that two machines share is refused, and the refusal lists their ids. If you change the machine and omit `--cwd`, the shell starts in that machine's home directory. Claude, Codex and shells run on outposts. An agent's attn commands reach the home. Spawning chief, crew and plugin agents on outposts is unavailable.

`attn terminal open` with a command types the command once the shell shows its first OSC 133 prompt. Called as a tool, it answers at once and types the command when that prompt comes. On the CLI it waits for the prompt. Before it opens a terminal, `attn terminal open` refuses known unsupported shells. If the first prompt takes more than 30 seconds, or the terminal ends first, nothing is typed and the terminal stays open: the CLI fails and reports the terminal's id, and a tool caller gets a notice in its inbox. A tool caller gets the same notice when the daemon restarts before the first prompt. When the daemon restarts while it types the command, the notice says instead that the command may have run: read the terminal for its effects before you run it again. A healthy start takes far less: first prompts took between 9 and 176 ms across fish, zsh and bash. The 30-second limit catches a broken startup, or startup files that turned the shell integration off. To continue in that terminal after a failure, use `send`. For a shell without command marks, open without a command.

An opened terminal is an ordinary interactive shell. The command enters the shell's history, so the user can recall it with ↑. The terminal records you as its parent and keeps running after your session closes. Close the terminal when its work is done.

- `attn terminal open [--host <machine|home>] [--down] [--desktop <ref>] [--cwd <dir>] [-- <command>...] [--json]`: open a shell beside you, or on a desktop or outpost
- `attn terminal close <terminal> [--desktop <ref>] [--json]`: close a shell

## Reach

A target is a terminal id, or a unique prefix of one, as printed by `ls`. `attn terminal open` prints the new terminal id. A session's name, short id, full id or unique prefix of it, or the name of a crew member in session, also works when that session shows in exactly one terminal. Shared Codex can show one session in several tiles. When it does, choose a terminal id. Every target belongs to your profile. A crew name follows the member's current session and never starts a session for a member between sessions.

If your session has tiles on several desktops, pass `--desktop` when you list, type, or close. If your session has several tiles on one desktop, `attn terminal open` also needs `--desktop` to select that desktop's active tile as the anchor.

- `ls` shows your desktop. `--all` shows all desktops in your profile.
- `read` and `wait` can inspect any terminal in your profile. `move` also reaches every desktop without `--desktop`.
- `attn terminal open`, `run`, `send` and `close` on another desktop require an explicit `--desktop <ref>`. A refusal prints the value to pass.
- Any agent can type into or move a shell. You can type into or move an agent only when the agent is you or below you in your delegation chain, including delegates' delegates. Your profile's chief can type into or move the terminal of any agent in the profile.
- `close` closes shells. Use `attn agent close` to close an agent.

Typing goes straight to the terminal, as keyboard input does. `send --text` writes literal bytes and does not press Enter for you. To submit text, use `send --keys Enter`. To run a shell command, use `run`. `send --keys C-c` interrupts the foreground program.

Keys: C-a through C-z, C-\, C-], C-^, C-_, Escape, Enter, Tab, Backspace, Space, Up, Down, Left, Right, Home, End, Delete, Insert, PageUp, PageDown, F1 through F12. send writes bytes directly, as a keyboard does.

- `attn terminal ls [--desktop <ref>] [--all] [--json]`: list the terminals on your desktop, or on every desktop
- `attn terminal send <terminal> [--text "<text>" | --keys <key>...] [--desktop <ref>] [--json]`: type text or keys into a terminal

## Move

`move` moves one terminal and keeps the terminal's process running. Without a target, the command moves your session's terminal. A session shown in several terminals needs an explicit terminal id. A chat has no terminal. `attn tile move` moves chats and every other kind of tile.

A `<desktop>` is the desktop's shortcut digit, its name as shown (case-insensitive), or its id. attn creates a missing numbered desktop on its shortcut slot. Listing, typing, and closing with `--desktop` require an existing desktop.

The terminal goes beside the destination's active tile. Your profile's current desktop never changes. The moved tile becomes active at the destination only when it was active at the source and the destination is not current. Moving an agent whose tile was removed gives the agent's existing terminal a tile at the destination. Move yourself and a shell with two calls:

    attn terminal move 8
    attn terminal move <shell-id> 8

- `attn terminal move [<terminal>] <desktop> [--json]`: move a terminal to another desktop

## Reading and waiting

`read` returns the rendered screen. `read --scrollback` includes retained history, and `--lines <n>` selects the last n lines of that history. `read --last` returns the last completed command's output. When output has been discarded from scrollback, `read` fails with an explicit error.

`run` requires a shell at its prompt. If a program is running, use `send` to talk to the program. `run --wait` reads the next completed command block and exits with the block's exit code. To attribute a block to a command, avoid concurrent writers to that shell. Shells without OSC 133 command marks do not support `run --wait`, `read --last`, or `wait --until prompt`. In those shells, use plain `run` and screen reads.

`wait --until prompt` waits for the shell prompt, after any command attn typed into that shell has finished. `wait --until exit` waits for the terminal process to exit. `--timeout <seconds>` bounds either wait and `run --wait`. When the timeout expires, the command exits 124. Without `--timeout`, waiting continues until the condition is met or your CLI connection closes. If the worker restarts or disconnects, the call fails visibly. It never leaves a command queued for later.

- `attn terminal read <terminal> [--last | --scrollback] [--lines <n>] [--json]`: read a terminal's screen, scrollback or last command
- `attn terminal run <terminal> "<command>" [--wait] [--timeout <seconds>] [--desktop <ref>] [--json]`: type a command into a shell at its prompt
- `attn terminal wait <terminal> --until prompt|exit [--timeout <seconds>] [--json]`: wait for a shell's prompt or a terminal's exit
