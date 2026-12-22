# Write or change a module

A module is a folder in your profile, declared by `module.toml`, that adds screens, data, commands, and programs to attn.

Read the part you need before editing:

- `attn module guide luau` — Luau screens, `store.list`, `attn.*`, `@rune/ui`, attn's elements, and screen data writes
- `attn module guide types` — Luau types for attn's data and every `attn.run` action
- `attn module guide programs` — background and on-call programs, JSON stdio protocol, `ATTN_MODULE_FILES`, and module data
- `attn module guide surface` — program-driven surface screens and node kinds (requires `surfaces_enabled`)

## Workflow

1. Run `attn module ls` to list modules, and `attn module show <module>` to inspect a module's screens, data, programs, and commands.
2. Run `attn module edit <module>` (or `attn module new <module>`) to get the module's folder. A built-in module's folder follows attn's updates until you change a file in it.
3. Edit files in that folder. attn leaves out dotfiles other than `.luaurc`, dot-prefixed folders, and the copies editors make (`name~`, `#name#`). For Luau screens, keep the path of each `store.list` call and the `key` of each `ui.list` stable across versions so the user's cursor and scroll position stay put. Script-local variables reset on reload, so put durable state in `[data]`.
4. Save. attn takes the folder on each save with no command: it validates `module.toml`, compiles every Luau script, starts each screen once against empty data, and runs the folder, as the next version when its files are new. When a save has a problem, the running version stays, and `attn module show <module>` lists each problem with its file and line. To wait for that check, run `attn module apply <module>`: it answers with the version or the problems. A save between two files of one change can run a mix of old and new.
5. Ask the user to open the screen (from the palette for a tile screen, or **Show \<Screen\> in the sidebar** in attention queue flow), then run `attn module show <module>` to check for runtime errors in draw or handlers. A screen no window shows reports no problems.
6. Look at a screen a tile shows with `attn surface shot <module>/<screen>`, and try it with `attn surface press <module>/<screen> <key>` (or `--at x,y`, a point of the picture). An open menu is not in the picture.

A `chat` screen is a chat card an agent places with `chat_place`. Its script restarts each time the card scrolls into view.

To revert, run `attn module undo <module>` (for a built-in module's first version, the built-in runs again). The folder keeps your edits, so the next save there, or the next start of attn's home, runs them again: change the files before then to keep the undo. To drop your profile's changes to a built-in module, run `attn module restore <module>`.

## module.toml

| Key | Takes |
|---|---|
| `name` | Module name matching its folder (lowercase letters, digits, dashes; not `attn`). Required. |
| `title` | Display name shown in tiles and the palette. Required. |
| `[screen.<name>]` | `script` (`.luau` file in the folder) or `surface` (a `[data.<name>]` written by a program), never both. `place`: `sidebar`, `tile`, `title-bar`, or `chat`. Optional `title`. A `title-bar` screen takes `at`: `start`, `end` (default), or `middle` (replaces the attention queue bar while its module fills the sidebar with the sidebar hidden). A `tile` or `sidebar` screen takes `opens`: the file types it opens, such as `["csv", "tsv"]` (see `attn.subject` in `attn module guide types`). |
| `[data.<name>]` | JSON data that screens read via `@attn/store`. Lives at the home, or only for the module's screens with `in = "window"` (until its window closes or switches profile) or `in = "machine"` (saved on this machine). Home data only: `saved = true` persists across restarts; `allow` lists its writers: `["person"]` (default), `"agent"`. |
| `[program.<name>]` | Process run at the home once the user starts it. `run`: command and args. `when`: `"always"` or `"on-call"`, or `every`: `"1m"` (cannot handle commands). With `every`, `when = "shown"` starts runs only while a desktop app shows a screen of the module in a tile or the sidebar. |
| `[command.<name>]` | Command routed by `attn module run` to a program. `effect`: `read`, `record`, or `act`. `allow`: `["person"]`, `["agent"]`, or both. `program`: the `[program]` that handles it. |
