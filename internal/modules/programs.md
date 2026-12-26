# Module programs and data

A module program is a home-machine process declared under `[program.<name>]` that writes module data and handles `[command.<name>]` calls.

## Lifecycle and files

- Start programs with `attn module start <module> [<program>]` and stop them with `attn module stop`. New programs wait for a start. Stopped ones stay stopped across pushes and restarts. Check state and stderr log paths with `attn module programs`.
- Each program runs in a fresh copy of the running version's files. Store durable state (caches, sessions, pictures its screens draw) in the folder named by `ATTN_MODULE_FILES`; a user-run setup script can locate that folder with `attn module files <module>`.
- Luau or data edits alone keep a started program running, unless `run` or a non-Luau file mentions `luau` (then `.luau` and `.luaurc` count). A push, folder save, or undo restarts the program if `[program.<name>]`, another file, or `effect` changes, a caller is added to `allow`, or a new command is not a `person` `act`.
- `when`: `"always"` restarts on crash (stopping in `crashed` if it crashes repeatedly). `when`: `"on-call"` spawns only while a command run is open and closes stdin when idle (never running two instances at once). `every`: `"1m"` runs periodically and cannot handle `[command]` entries.
- With `every` and `when = "shown"`, a run whose time comes while no tile or sidebar shows the module starts as soon as one does, and a run already going finishes.
- On stop, attn closes stdin and terminates the process 3 seconds later; stdout lines written before exit still apply.
- Screens read a program's state in `store.of("attn").read.value("programs", "<module>/<program>", "state")`: `stopped`, `changed`, `crashed`, or `started`. A plugin update that changes a program stops it in `changed` until someone starts it again.
- For a screen's pictures, write to a temp file in `ATTN_MODULE_FILES`, rename atomically, and only then reference the name in module data. Use a new filename when replacing an image, because attn caches a loaded picture while the screen stays shown.

## Stdout / stdin JSON protocol

Write one JSON object per line to stdout (a line over 16 MiB terminates the program):

- `{"put": ["inbox", "chats", "111"], "value": {...}}` — sets a path under a `[data.<name>]` declared without `in`. After an initial map put, put changed items individually so screens redraw only changed rows.
- `{"remove": ["inbox", "chats", "111"]}` — removes the value at that path.
- `{"changes": [{"put": [...], "value": ...}, {"remove": [...]}]}` — applies a batch atomically as one save and one screen update (on error, none applies and stderr logs why).
- `{"get": ["inbox", "chats"]}` — reads a path (including `saved = true` data across restarts). attn replies on stdin in order, seeing earlier lines: `{"got": [...], "value": ...}`, `{"got": [...]}` when absent, or `{"got": [...], "reason": "..."}` on refusal. A command run can arrive before the reply: keep it until then.
- `{"event": "<name>", "value"?: ..., "tile"?: "<id>"}` — says that an event happened (see Events).
- `{"run": "<run id>", "outcome": "ok" | "refused" | "unknown", "result"?: ..., "reason"?: "..."}` — answers a command run (`result` on `ok`, of the type the command declares; `reason` on `refused` or `unknown`).

For each command run, attn writes `{"run": "<run id>", "command": "<name>", "args": {...}, "tile"?: {"id": "...", "subject"?: ...}}` to stdin; `tile` is the module's tile whose screen ran it or that `attn tile call` named; a run from `attn module run` has none. Its `id` is opaque: `attn tile` commands take it, and it changes when the tile moves to another desktop. Answer each run once (in any order); unanswered runs end `unknown` if the program exits. attn saves `record` and `act` runs and never sends a `run` id twice, so use it as an idempotency key. A repeat for that command waits or replays. Any other command or module is refused. Once a `read` ends, its id runs again.

Agents and users can also read and write the same data directly with `attn module data get`, `attn module data put`, and `attn module data remove` (taking a JSON array of path parts, where `allow` permits the caller) and run commands with `attn module run`.

## Command arguments and results

Every `[command.<name>]` requires a `program`. `args` maps names to types, and `result` is a type: `"string"`, `"integer"`, `"number"`, `"boolean"`, a list such as `["string"]`, or a table. A `?` suffix marks an optional field:

```toml
[command.search]
program = "worker"
effect = "read"
allow = ["agent"]
args = { text = "string", "limit?" = "integer" }
result = [{ id = "string" }]
```

- attn refuses mismatched `args` with the field name before calling the program. Without `args`, a command takes any object.
- A mismatched `result` on `ok` ends the run `unknown` with the field name and no result. attn drops any undeclared `result`.
- A `read` may change only what the module's own screens show, such as the selected row: screens run it without a press, as on a scroll, and agents run it without asking the user. Any other change, such as to the user's file, makes it a `record` or an `act`.

## Events

Declare each event, with the type of its `value` if it has one:

```toml
[event.selected]
value = { path = "string" }
```

`attn tile wait <tile> selected` waits for it and prints the value. With `tile`, a run's tile `id`, the event is about that tile alone; without it, about every tile of the profile that shows the module. attn saves no event, so give the current value a `read` command too.
