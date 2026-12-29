# Write or change a module

A module is a folder in your profile, declared by `module.toml`, that adds screens, data, commands, and programs to attn. Its screens show in the desktop app, and its `chat` screens also on the user's phone.

Read the part you need before editing:

- `attn module guide luau` — Luau screens, `store.list`, `attn.*`, `@rune/ui`, attn's elements, and screen data writes
- `attn module guide types` — Luau types for attn's data and every `attn.run` action
- `attn module guide programs` — background and on-call programs, JSON stdio protocol, command types, `ATTN_MODULE_FILES`, module data, and events
- `attn module guide surface` — program-driven surface screens and node kinds

## Change a module

Always change a pulled copy and push it, even on the home's machine: one change is then one version and one undo, and the user never sees a half-done step.

1. Find the module with `attn module ls`.
2. Copy it with `attn module pull <module> --to <folder>`. The folder must be new or empty.
3. Change the copy. In Luau screens, keep the path of each `store.list` call and the `key` of each `ui.list`, so the user's cursor and scroll position stay put. Script-local variables reset with each version, so keep lasting state in `[data]`.
4. Run `attn module push <folder>`. attn reads `module.toml`, compiles every script, and starts each screen once without drawing it. A copy with no problem runs at once, and the answer names its version. Otherwise the answer lists the problems and nothing changes. attn starts new programs on push. Do not start a stopped program unless the user asks. To change the module again, change the same copy and push it: you need no new pull.
5. Run `attn module open <module> [<screen>]` to put the screen in a tile on the user's current desktop. To see a screen with `opens`, open a file of its type with `attn open <file>` instead. To see a `sidebar` screen in the sidebar, ask the user to pick **Show \<Screen\> in the sidebar** in the command palette, in attention queue flow; for a `shelf` screen, **Show \<Screen\> as the shelf**. attn cannot open a `title-bar`, `shelf` or `chat` screen in a tile.
6. Look at the tile with `attn surface shot <module>/<screen>`. Try it with `attn surface press <module>/<screen> <key>` for the keys of its `ui.keys`, or with `--at x,y`, a point of the picture. An open menu or popover is not in the picture.
7. Run `attn module show <module>` for the errors a screen raised while someone used it, and for its warnings: props or colours that the screen ignored.

To make a new module, write a folder with a `module.toml` and push it. The `name` in `module.toml` becomes the module's name, whatever the folder is called. Before you change it again, pull it into a new folder: a push from a folder that was not pulled replaces what the user changed since.

A push carries every file in the folder, except dotfiles other than `.luaurc`, folders whose names start with a dot, and the copies that editors make (`name~`, `#name#`).

A `chat` screen is a chat card that an agent places with `attn chat place`. Its script restarts each time the card scrolls into view. On a phone, the card fills the chat width and has no hover or key shortcuts, so let rows wrap. Desktop-window commands, such as `file.open`, are refused there with a reason, and attn's own data omits `shown`, `bot_maker`, `keys`, `drag`, and `window`.

### Go back to an earlier version

Run `attn module undo <module>` to run the version that ran before. Before a built-in module's first version, the built-in ran. To run any other version, older or newer, pass `--to <version>` with a number that `attn module show` lists. To run a built-in module as attn ships it, run `attn module restore <module>`. Your versions stay.

### When it goes wrong

- **The module changed since you pulled it.** Pull it into another new folder and make your change again there. Do not copy your old files over it: that drops the change made since.
- **A program does not run.** `attn module programs <module>` gives its state and the path of its log.

## module.toml

| Key | Takes |
|---|---|
| `name` | Module name (lowercase letters, digits, dashes; not `attn`). Required. |
| `title` | Display name shown in tiles and the palette. Required. |
| `api` | Module API version (whole number `1` or higher, default `1`). Optional. Raise `api` when the module needs a newer API or its API is retired. |
| `[screen.<name>]` | `script` (`.luau` file in the folder) or `surface` (a `[data.<name>]` written by a program), never both. `place`: `sidebar`, `tile`, `title-bar`, `shelf`, or `chat`. Optional `title`. A `title-bar` screen takes `at`: `start`, `end` (default), or `middle` (replaces the attention queue bar while its module fills the sidebar with the sidebar hidden). A `tile` or `sidebar` screen takes `opens`: the file types it opens, such as `["csv", "tsv"]` (see `attn.subject` in `attn module guide types`). The screen gets the file's path, plus its machine on an outpost. A program runs where the file lies to read the file and answer a `read_only` command. |
| `[data.<name>]` | JSON data at the home, shared by every client and read via `@attn/store`. Optional `saved = true` keeps values across home restarts. Both people and agents can write module data, except surface data (which changes only through its program). |
| `[program.<name>]` | Process that runs at the home, and on an outpost for calls from a tile whose file lies there. `run`: command and args, such as `["python3", "worker.py"]`. `when`: `"always"` or `"on-call"`, or `every`: `"1m"` (home only, cannot handle commands). With `every`, `when = "shown"` starts runs only while a desktop app shows a screen of the module in a tile or the sidebar. |
| `[command.<name>]` | Command routed by `attn module run` to a program. Required: `program` (the `[program.<name>]` that handles it). Optional `read_only = true`: lets agents run it in `attn_record` and skips saving the run. Optional `title`: puts a command that needs no arguments in the palette and lets the person give it a key. Optional `args` and `result`: the types it takes and returns (see `attn module guide programs`). |
| `[event.<name>]` | Something the module's program says happened, which `attn tile wait` waits for. Optional `value`: the type of the event's value (see `attn module guide programs`). |
