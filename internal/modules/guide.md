# Write or change a module

A module is a folder in your profile, declared by `module.toml`, that adds screens, data, commands, and programs to attn.

Read the part you need before editing:

- `attn module guide luau` — Luau screens, `store.list`, `attn.*`, `@rune/ui`, attn's elements, and screen data writes
- `attn module guide types` — Luau types for attn's data and every `attn.run` action
- `attn module guide programs` — background and on-call programs, JSON stdio protocol, `ATTN_MODULE_FILES`, and module data
- `attn module guide surface` — program-driven surface screens and node kinds (requires `surfaces_enabled`)

## Change a module

You change a copy of the module on your own machine and send the whole copy back. The module lives in a folder at the home. The user can edit that folder directly, and attn runs each save there. Pull and push even when you run on the home's machine: one change is then one version and one undo, and the user never sees a half-done step.

1. Find the module with `attn module ls`, then read its screens, data, programs, and commands with `attn module show <module>`.
2. Copy it with `attn module pull <module> --to <folder>`. The folder must be new or empty.
3. Read `module.toml` and the scripts your change touches.
4. Change the copy. In Luau screens, keep the path of each `store.list` call and the `key` of each `ui.list`, so the user's cursor and scroll position stay put. Script-local variables reset with each version, so keep lasting state in `[data]`.
5. Run `attn module push <folder>`. attn reads `module.toml`, compiles every script, and starts each screen once against empty data. A copy with no problem runs at once, and the answer names its version. Otherwise the answer lists each problem with its file and line, and nothing changes. To change the module again, change the same copy and push it: you need no new pull.
6. Run `attn module open <module>` to put the screen in a tile on the user's current desktop. To see a `sidebar` screen in the sidebar, ask the user to pick **Show \<Screen\> in the sidebar** in attention queue flow. attn cannot open a `title-bar` or `chat` screen in a tile.
7. Look at the tile with `attn surface shot <module>/<screen>`. `attn module open` does not move the user's view, so when attn says that no window shows the tile, ask the user to bring it into view. Try it with `attn surface press <module>/<screen> <key>`, or with `--at x,y`, a point of the picture. An open menu is not in the picture.
8. Run `attn module show <module>` again for the errors a screen raised while someone used it, and for its warnings: props or colours that the screen ignored. A screen that no window shows reports neither.
9. Tell the user what changed. Name each program that the push lists as waiting: only the user can start a program.

To make a new module, write a folder with a `module.toml` and push it. The `name` in `module.toml` becomes the module's name, whatever the folder is called.

A push carries every file in the folder, except dotfiles other than `.luaurc`, folders whose names start with a dot, and the copies that editors make (`name~`, `#name#`).

A `chat` screen is a chat card that an agent places with `chat_place`. Its script restarts each time the card scrolls into view.

### Go back to an earlier version

Run `attn module undo <module>` to run the version that ran before. Before a built-in module's first version, the built-in ran. To run any other version, older or newer, pass `--to <version>` with a number that `attn module show` lists. To run a built-in module as attn ships it, run `attn module restore <module>`. Your versions stay.

Undo also writes the version's files into the module's folder. When no version holds the files that were there, such as a save with a problem, attn first keeps them as a version that did not run.

### When it goes wrong

- **The push lists problems.** Fix them in the copy and push again. The version before keeps running.
- **The module changed since you pulled it.** Pull it into another new folder, make your change there, and push that folder.
- **The push is too large.** Keep a large file that a program needs in the folder that `attn module files <module>` prints, not in the module.
- **A screen shows an error or stays empty.** Read `attn module show <module>` while a window shows the screen. `attn module guide luau` says what each kind of error does.
- **A program does not run.** `attn module programs <module>` gives its state and the path of its log. A program that a push changed waits until the user starts it again.

## module.toml

| Key | Takes |
|---|---|
| `name` | Module name (lowercase letters, digits, dashes; not `attn`). Required. |
| `title` | Display name shown in tiles and the palette. Required. |
| `[screen.<name>]` | `script` (`.luau` file in the folder) or `surface` (a `[data.<name>]` written by a program), never both. `place`: `sidebar`, `tile`, `title-bar`, or `chat`. Optional `title`. A `title-bar` screen takes `at`: `start`, `end` (default), or `middle` (replaces the attention queue bar while its module fills the sidebar with the sidebar hidden). A `tile` or `sidebar` screen takes `opens`: the file types it opens, such as `["csv", "tsv"]` (see `attn.subject` in `attn module guide types`). |
| `[data.<name>]` | JSON data that screens read via `@attn/store`. Lives at the home, or only for the module's screens with `in = "window"` (until its window closes or switches profile) or `in = "machine"` (saved on this machine). Home data only: `saved = true` persists across restarts; `allow` lists its writers: `["person"]` (default), `"agent"`. |
| `[program.<name>]` | Process run at the home once the user starts it. `run`: command and args. `when`: `"always"` or `"on-call"`, or `every`: `"1m"` (cannot handle commands). With `every`, `when = "shown"` starts runs only while a desktop app shows a screen of the module in a tile or the sidebar. |
| `[command.<name>]` | Command routed by `attn module run` to a program. `effect`: `read`, `record`, or `act`. `allow`: `["person"]`, `["agent"]`, or both. `program`: the `[program]` that handles it. Optional `title`: puts a command that a person may run, and that needs no arguments, in the palette, and lets the person give it a key. Optional `args` and `result`: the types it takes and returns (see `attn module guide programs`). |
