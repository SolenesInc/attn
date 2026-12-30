# Write or change a module

A module, declared by `module.toml`, adds screens, data, commands, and programs to one profile. Its screens show in the desktop app, and its `chat` screens also on the user's phone.

Read the part you need before editing:

- `attn module guide luau` — Luau screens, `store.list`, `attn.*`, `@rune/ui`, attn's elements, and screen data writes
- `attn module guide types` — Luau types for attn's data and every `attn.run` action
- `attn module guide programs` — background and on-call programs, JSON stdio protocol, command types, `ATTN_MODULE_FILES`, module data, and events
- `attn module guide surface` — program-driven surface screens and node kinds

## Change a module

Install modules from a Git URL or a local folder. Each install, update, or reload validates all files atomically, records the source on the new version, and keeps the running version untouched on error.

1. List modules and their sources with `attn module ls`.
2. To edit an existing module, copy its running files to a local folder with `attn module fork <module> --to <folder>`. The folder must be new or empty. The running module and its source stay untouched until you install the folder.
3. Edit the files. In Luau screens, keep the path of each `store.list` call and the `key` of each `ui.list`, so the user's cursor and scroll position stay put. Script-local variables reset with each version, so keep lasting state in `[data]`.
4. Run `attn module install <folder>` (or `attn module reload <module>` once `<module>` already runs from that folder). attn reads `module.toml`, checks the API target, compiles every script, and starts each screen once without drawing it. A valid copy runs immediately and starts new or changed programs. Do not start a stopped program unless the user asks.
5. Run `attn module open <module> [<screen>]` to put the screen in a tile on the user's current desktop. To see a screen with `opens`, open a file of its type with `attn open <file>` instead. To see a `sidebar` screen in the sidebar, ask the user to pick **Show \<Screen\> in the sidebar** in the command palette, in attention queue flow; for a `shelf` screen, **Show \<Screen\> as the shelf**. attn cannot open a `title-bar`, `shelf` or `chat` screen in a tile.
6. Look at the tile with `attn surface shot <module>/<screen>`. Try it with `attn surface press <module>/<screen> <key>` for the keys of its `ui.keys`, or with `--at x,y`, a point of the picture. An open menu or popover is not in the picture.
7. Run `attn module show <module>` for the errors a screen raised while someone used it, and for its warnings: props or colours that the screen ignored.

To create a new module, run `attn module new <name> --to <folder>` (or write a folder with `module.toml`), edit it, and run `attn module install <folder>`. To install from Git, run `attn module install <git-url> [--ref <branch|tag>]`, and fetch newer commits with `attn module update <module>`. The `name` in `module.toml` becomes the module's name, whatever the folder or repository is called.

Installing or reloading from a folder carries every file in the folder (up to 4 MiB), except dotfiles other than `.luaurc`, folders whose names start with a dot, and editor backups (`name~`, `#name#`).

A `chat` screen is a chat card that an agent places with `attn chat place`. Its script restarts each time the card scrolls into view. On a phone, the card fills the chat width and has no hover or key shortcuts, so let rows wrap. Desktop-window commands, such as `file.open`, are refused there with a reason, and attn's own data omits `shown`, `bot_maker`, `keys`, `drag`, and `window`.

### Go back to an earlier version

Run `attn module undo <module>` to run the previous version and restore its source. Before a built-in or plugin module's first custom version, version `0` ran. Pass `--to <version>` with any number `attn module show` lists to switch to that version. Run `attn module restore <module>` to return a built-in or plugin module to version `0`, or to return a locally forked Git module to its newest Git version in history offline (then run `attn module update <module>` for newer commits). Saved versions stay in history.

### When it goes wrong

- **Reload says the source folder is missing or its machine is offline.** If you moved the folder, run `attn module install <new-path>`. To recreate it from the running version, run `attn module fork <module>`. If the source machine is offline, bring it online or install a copy from another machine.
- **A program does not run.** `attn module programs <module>` gives its state and the path of its log.

## module.toml

| Key | Takes |
|---|---|
| `name` | Module name (lowercase letters, digits, dashes; not `attn`). Required. |
| `title` | Display name shown in tiles and the palette. Required. |
| `api` | Module API version (whole number `1` or higher, default `1`). Optional. Raise `api` when the module needs a newer API or its API is retired. |
| `[screen.<name>]` | `script` (`.luau` file in the folder) or `surface` (a `[data.<name>]` written by a program), never both. `place`: `sidebar`, `tile`, `title-bar`, `shelf`, or `chat`. Optional `title`. A `title-bar` screen takes `at`: `start`, `end` (default), or `middle` (replaces the attention queue bar while its module fills the sidebar with the sidebar hidden). A `tile` or `sidebar` screen takes `opens`: the file types it opens, such as `["csv", "tsv"]` (see `attn.subject` in `attn module guide types`). The screen gets the file's path, plus its machine on an outpost. A program runs where the file lies to read the file and answer a `read_only` command. |
| `[data.<name>]` | JSON data at the home, shared by every client and read via `@attn/store`. Optional `saved = true` keeps values across home restarts, and `split = true` with it saves each key in its own file. Both people and agents can write module data, except surface data (which changes only through its program). |
| `[program.<name>]` | Process that runs at the home, and on an outpost for calls from a tile whose file lies there. `run`: command and args, such as `["python3", "worker.py"]`. `when`: `"always"` or `"on-call"`, or `every`: `"1m"` (home only, cannot handle commands). With `every`, `when = "shown"` starts runs only while a desktop app shows a screen of the module in a tile or the sidebar. |
| `[command.<name>]` | Command routed by `attn module run` to a program. Required: `program` (the `[program.<name>]` that handles it). Optional `read_only = true`: lets agents run it in `attn_record` and skips saving the run. Optional `title`: puts a command that needs no arguments in the palette and lets the person give it a key. Optional `args` and `result`: the types it takes and returns (see `attn module guide programs`). |
| `[event.<name>]` | Something the module's program says happened, which `attn tile wait` waits for. Optional `value`: the type of the event's value (see `attn module guide programs`). |
