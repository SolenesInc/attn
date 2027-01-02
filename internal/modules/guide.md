# Modules

A module, declared by `module.toml`, adds screens, data, commands, and programs to one profile across sessions. Its screens run in the desktop app, and its `chat` screens also run on the phone. For a one-task UI tied to one session, use a session surface instead (`attn surface guide`).

Read the part you need before editing:

- `attn module guide luau` — Luau screens, `store.list`, `@rune/ui`, attn's parts, and screen data writes
- `attn module guide types` — Luau types for attn's data, `ui.*`, and every `attn.run` action
- `attn module guide programs` — program lifecycle, outposts, JSON stdio protocol, command types, `ATTN_MODULE_FILES`, and events
- `attn module guide surface` — program-driven module surfaces and node kinds

## Install, edit, and check a module

1. List modules, running versions, and sources with `attn module ls`.
2. To edit an existing module, copy its running files (not its saved data) into a new or empty local folder with `attn module fork <module> --to <folder>`. What runs stays untouched until you install the folder. To start a new module, run `attn module new <name> --to <folder>`.
3. Edit the files. The `name` in `module.toml` names the module, whatever the folder or repository is called.
4. Run `attn module install <folder>` (or `attn module reload <module>` once `<module>` already runs from that folder). attn checks `module.toml`, `api`, every Luau script, and saved-data rules before switching; on error, the running version stays.
5. Open a `tile` or `sidebar` screen on the current desktop with `attn module open <module> [<screen>] [--subject <value>]`, or open a matching file with `attn open <file>` for a screen with `opens`. To show a `sidebar` screen in the sidebar (attention queue flow), ask the user to pick **Show \<Screen\> in the sidebar** in the palette; for a `shelf` screen, **Show \<Screen\> as the shelf**; for a `dialog` screen, **Show dialogs with \<Screen\>**. `title-bar`, `shelf`, `chat`, and `dialog` screens do not open in tiles.
6. Inspect a tile with `attn surface shot <module>/<screen>` and drive it with `attn surface press <module>/<screen> <key>` (or `--at x,y`). Open menus and popovers do not appear in screenshots.
7. Run `attn module show <module>` for runtime script errors and warnings (ignored props or colors, or text passed to `warn`).

To install from Git, run `attn module install <git-url> [--ref <branch|tag>]`. Fetch newer commits with `attn module update <module>`.

Folder installs and reloads transfer every file up to 4 MiB, skipping dotfiles other than `.luaurc`, dot-folders, and editor backups (`name~`, `#name#`).

`attn module remove <module>` deletes the module's saved versions, saved data, and program files from the profile. Keeping a forked or local copy of the files does not preserve saved data. The local source folder on disk stays untouched.

A `chat` screen is placed in a chat with `attn chat place` and restarts each time it scrolls into view. On a phone, the card fills the chat width with no hover or shortcuts, desktop commands such as `file.open` are refused, and `store.of("attn")` omits `shown`, `bot_maker`, `keys`, `drag`, and `window`.

### Undo and restore

Run `attn module undo <module>` to switch back to the previous version and its source without touching local folders. Pass `--to <version>` with any number from `attn module show` (or `0` for a shipped built-in or plugin copy). Run `attn module restore <module>` to return a built-in or plugin module to version `0`, or a forked Git module to its newest saved Git version offline (then run `attn module update <module>` for newer commits).

### Troubleshooting

- **Reload reports a missing folder or offline machine.** Run `attn module install <new-path>` if you moved the folder, or `attn module fork <module>` to recreate it from the running version. If its machine is offline, bring it online or install from another machine.
- **A program is not running.** Run `attn module programs <module>` for its state, machine, and stderr log path.

## module.toml

| Key | Takes |
|---|---|
| `name` | Module name: lowercase letters, digits, and dashes, starting with a letter, not `attn`. Required. |
| `title` | Display name in tiles and the palette. Required. |
| `api` | Module API version (whole number `1` or higher, default `1`). Optional. |
| `[screen.<name>]` | `script` (`.luau` file) or `surface` (a `[data.<name>]` written by a program), never both. `place`: `tile`, `sidebar`, `title-bar`, `shelf`, `chat`, or `dialog`. Optional `title`. On `title-bar`, `at` sets side: `start` (left), `end` (right, default), or `middle` (replaces the attention queue bar while its module draws a hidden sidebar). Optional `subject` type (such as `"file"` or `"folder"`). On `tile` or `sidebar`, `opens` lists lower-case extensions such as `["csv", "tsv"]` and implies `subject = "file"` (see `attn.subject` in `attn module guide types`). |
| `[data.<name>]` | JSON data kept at the home and shared by every client. `saved = true` persists values across home restarts, and `split = true` with it saves each key in its own file. Optional `list = { title = "<field>", newest = "<field>" }` exposes a map of items for palette commands (`args = { item = "data.<name>" }`): `title` names each item's display field, and optional `newest` names an RFC 3339 timestamp field to sort the most recently used item first. People, agents, screens, and module programs can write non-surface data. Surface data changes only through its program. |
| `[program.<name>]` | `run`: command and args, such as `["python3", "worker.py"]`. Pick one mode: `when = "always"` (stays running), `when = "on-call"` (runs per command call), or `every = "1m"` (periodic at the home only; cannot handle commands). With `every`, `when = "shown"` runs only while a desktop window shows a screen of the module (tile, sidebar, chat card, or linked file in the Asks panel; not title bar, shelf, dialog, or phone). |
| `[command.<name>]` | Named action for the command palette, `attn module run`, or `attn tile call`. Set exactly one target: `program` (a `[program.<name>]` with `when = "always"` or `"on-call"`), `screen` (a `tile` or `sidebar` screen without `opens`, whose Luau `action(command, args)` runs when opened), or `data` (a `[data.<name>]` where attn saves `args` with an `at` timestamp as a new item under the run id). Set `title` to offer it in the command palette and shortcut editor. `description`, `search`, `icon`, `ask` and `new` shape its row and its question (see **Palette commands** in `attn module guide luau`). Optional `read_only = true` for a program command (runnable in `attn_record`, run id not saved), `where` (`"home"`, `"subject"`, or `"args.<field>"`), `args`, and `result` types (see `attn module guide programs`). |
| `[event.<name>]` | Event emitted by a program and waited on by `attn tile wait`. Optional `value` type. |
