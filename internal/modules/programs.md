# Module programs and data

A module program is a process declared under `[program.<name>]` that writes module data and handles `[command.<name>]` calls. It runs at the home, and also on an outpost for calls from a tile whose file is there (see Outposts).

## Lifecycle and files

- New programs start by themselves, except in a plugin's version. Stopped ones stay stopped across installs, updates, reloads, and restarts. Start with `attn module start <module> [<program>]`, stop with `attn module stop`. Check state and stderr log paths with `attn module programs`.
- Each program runs in a fresh copy of the running version's files. At the home, store durable state (caches, sessions, pictures its screens draw) in the folder named by `ATTN_MODULE_FILES`; a user-run setup script can locate that folder with `attn module files <module>`. On an outpost that folder starts empty and lasts only for that process.
- An install, update, reload, or undo starts new programs and restarts a started one when `[program.<name>]` or any non-Luau file besides `module.toml` changes. Other `module.toml` edits never restart a program. `.luau` and `.luaurc` edits restart none unless `run` or another non-Luau file mentions `luau`.
- `when`: `"always"` restarts on crash at the home (stopping in `crashed` if it crashes repeatedly). `when`: `"on-call"` spawns only while a command run is open and closes stdin when idle (never running two instances at once on one machine). `every`: `"1m"` runs periodically, only at the home, and cannot handle `[command]` entries.
- With `every` and `when = "shown"`, a run whose time comes while no tile or sidebar shows the module starts as soon as one does, and a run already going finishes.
- On stop, attn closes stdin and terminates the process 3 seconds later; stdout lines written before exit still apply.
- Screens read a program's state in `store.of("attn").read.value("programs", "<module>/<program>", "state")`: `stopped`, `changed`, `crashed`, or `started`. A plugin update or restore that changes a program stops it in `changed` until someone starts it again.
- For a screen's pictures, write to a temp file in `ATTN_MODULE_FILES`, rename atomically, and only then reference the name in module data. Use a new filename when replacing an image, because attn caches a loaded picture while the screen stays shown. A process on an outpost cannot supply pictures, because `ui.image` reads only the home's folder.

## Outposts

- Calls from a tile whose file is on an outpost go to a process there, so the program opens the subject's `path` itself. Other calls go to the home.
- That process starts on the first call there when the program is started at the home. Its command (such as `python3`) must exist on the outpost.
- A dropped connection keeps an outpost process up with its memory and open runs. While away, stdin stays open and stdout is unread (a full pipe blocks writes). New calls end `refused` at once. On reconnect, lines arrive once both ways and open runs get the program's answer.
- A process ends when stopped, its files change, the outpost leaves or is removed, or attn restarts on either machine. `"on-call"` ends when idle. On exit, or a stop while away (unread lines are dropped), open runs end `unknown`. Only the next call starts a process again.
- One process per machine, with separate memory. Module data lives at the home, shared across machines.

## Stdout / stdin JSON protocol

Write one JSON object per line to stdout (a line over 16 MiB terminates the program):

- `{"put": ["inbox", "chats", "111"], "value": {...}}` — sets a path under `[data.<name>]`. After an initial map put, put changed items individually so screens redraw only changed rows.
- `{"remove": ["inbox", "chats", "111"]}` — removes the value at that path.
- `{"changes": [{"put": [...], "value": ...}, {"remove": [...]}]}` — applies a batch atomically as one save and one screen update (on error, none applies and stderr logs why).
- `{"get": ["inbox", "chats"]}` — reads a path (including `saved = true` data across restarts). attn replies on stdin in order, seeing earlier lines: `{"got": [...], "value": ...}`, `{"got": [...]}` when absent, or `{"got": [...], "reason": "..."}` on refusal. A command run can arrive before the reply: keep it until then.
- `{"event": "<name>", "value"?: ..., "tile"?: "<id>"}` — says that an event happened (see Events).
- `{"run": "<run id>", "outcome": "ok" | "refused" | "unknown", "result"?: ..., "reason"?: "..."}` — answers a command run (`result` on `ok`, of the type the command declares; `reason` on `refused` or `unknown`).

For each command run, attn writes `{"run": "<run id>", "command": "<name>", "args": {...}, "tile"?: {"id": "...", "subject"?: ...}}` to stdin; `tile` is the module's tile whose screen ran it or that `attn tile call` named; a run from `attn module run` has none. Its `id` is opaque: `attn tile` commands take it, and it changes when the tile moves to another desktop. Answer each run once (in any order); unanswered runs end `unknown` if the program exits. Unless a command sets `read_only = true`, attn saves the run and never sends a `run` id twice, so use it as an idempotency key. A repeat for that command waits or replays. Any other command or module is refused. Once a `read_only` run ends, its id runs again.

Agents and users can also read and write module data directly with `attn module data get`, `attn module data put`, and `attn module data remove` (taking a JSON array of path parts; surface data changes only through its program) and run commands with `attn module run`.

## Command arguments and results

Every `[command.<name>]` requires a `program`. `args` maps names to types, and `result` is a type: `"string"`, `"integer"`, `"number"`, `"boolean"`, a list such as `["string"]`, or a table. A `?` suffix marks an optional field:

```toml
[command.search]
program = "worker"
read_only = true
args = { text = "string", "limit?" = "integer" }
result = [{ id = "string" }]
```

- attn refuses mismatched `args` with the field name before calling the program. Without `args`, a command takes any object.
- A mismatched `result` on `ok` ends the run `unknown` with the field name and no result. attn drops any undeclared `result`.
- Set `read_only = true` only when the command changes nothing outside what the module's own screens show, such as the selected row, because agents can run it in `attn_record` without asking the user. Leave it off for any other change, such as to the user's files.

## Events

Declare each event, with the type of its `value` if it has one:

```toml
[event.selected]
value = { path = "string" }
```

`attn tile wait <tile> selected` waits for it and prints the value. With `tile`, a run's tile `id`, the event is about that tile alone; without it, about every tile of the profile that shows the module. attn saves no event, so give the current value a `read_only` command too.

## Read the garden

To read the garden, run the `attn` CLI with `--json`, such as `attn seed search` or `attn seed show`. Pass `--profile "$ATTN_MODULE_PROFILE"` for the module's profile. At the home and on outposts, attn puts its own `attn` first on `PATH`.

```sh
attn seed search "login timeout" --profile "$ATTN_MODULE_PROFILE" --json
```

attn does not tell a program when a seed changes. Read again when you need fresh data, for example with `every`.
