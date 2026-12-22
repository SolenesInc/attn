# Write or change a module

A module is a folder in your profile, declared by `module.toml`, that adds screens, data, commands, and programs to attn. A screen draws in `sidebar`, `tile`, or `title-bar` from either a Luau script or a program-written surface.

Read the part you need before editing:

- `attn module guide luau` — Luau screens, `store.list`, `attn.*`, `@rune/ui`, attn's elements, and screen data writes
- `attn module guide types` — Luau types for attn's data and every `attn.run` action
- `attn module guide programs` — background and on-call programs, JSON stdio protocol, `ATTN_MODULE_FILES`, and module data
- `attn module guide surface` — program-driven surface screens and node kinds (requires `surfaces_enabled`)

## Workflow

1. Run `attn module ls` to list modules, and `attn module show <module>` to inspect a module's screens, data, programs, and commands.
2. Run `attn module edit <module>` (or `attn module new <module>`) to get the module's folder. The first edit of a built-in module copies it into your profile.
3. Edit files in that folder. Dotfiles other than `.luaurc` (and dot-prefixed folders) are ignored when building a version. For Luau screens, keep the path of each `store.list` call and the `key` of each `ui.list` stable across versions so the user's cursor and scroll position stay put. Script-local variables reset on reload, so put durable state in `[data]`.
4. Run `attn module apply <module>`. attn validates `module.toml`, compiles every Luau script, and starts each screen once against empty data. On refusal, the running version stays.
5. Ask the user to open the screen (from the palette for a tile screen, or **Show \<Screen\> in the sidebar** in attention queue flow), then run `attn module show <module>` to check for runtime errors in draw or handlers. A screen no window shows reports no problems.
6. Look at a screen a tile shows with `attn surface shot <module>/<screen>`, and try it with `attn surface press <module>/<screen> <key>` (or `--at x,y`, a point of the picture). An open menu is not in the picture.

To revert, run `attn module undo <module>` (the folder keeps your edits; for a built-in module's first version, the built-in runs again). To discard your profile's copy of a built-in module, run `attn module restore <module>`.

## module.toml

| Key | Takes |
|---|---|
| `name` | Module name matching its folder (lowercase letters, digits, dashes; not `attn`). Required. |
| `title` | Display name shown in tiles and the palette. Required. |
| `[screen.<name>]` | `script` (`.luau` file in the folder) or `surface` (a `[data.<name>]` written by a program), never both. `place`: `sidebar`, `tile`, or `title-bar`. Optional `title`. A `title-bar` screen takes `at`: `start`, `end` (default), or `middle` (replaces the attention queue bar while its module fills the sidebar with the sidebar hidden). |
| `[data.<name>]` | Home-stored JSON data, read by screens via `@attn/store` and via `attn module data get`, `attn module data put`, and `attn module data remove`. `saved = true` persists across restarts. `allow`: writers allowed, `["person"]` by default (`"agent"` allows agent sessions). |
| `[program.<name>]` | Process run at the home once the user starts it. `run`: command and args. `when`: `"always"` or `"on-call"`, or `every`: `"1m"` (cannot handle commands). With `every`, `when = "shown"` starts runs only while a desktop app shows a screen of the module in a tile or the sidebar. |
| `[command.<name>]` | Command routed by `attn module run` to a program. `effect`: `read`, `record`, or `act`. `allow`: `["person"]`, `["agent"]`, or both. `program`: the `[program]` that handles it. |
